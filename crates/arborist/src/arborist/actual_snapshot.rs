//! Operation-scoped loadActual sharing and transplantation.
use crate::{Arborist, Error, Inventory, Node, Tree};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Share one complete filesystem scan. A new operation after an install
/// should use a new snapshot, just as it would for load_virtual_cached.
#[derive(Default)]
pub struct ActualSnapshot {
    loading: Mutex<()>,
    ready: OnceLock<Tree>,
}

impl ActualSnapshot {
    pub fn get(&self) -> Option<&Tree> {
        self.ready.get()
    }

    fn load(&self, scan: impl FnOnce() -> Result<Tree, Error>) -> Result<&Tree, Error> {
        if let Some(tree) = self.get() {
            return Ok(tree);
        }
        let _guard = self.loading.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tree) = self.get() {
            return Ok(tree);
        }
        let tree = scan()?;
        Ok(self.ready.get_or_init(|| tree))
    }
}

impl Arborist {
    pub fn load_actual_cached<'a>(&self, slot: &'a ActualSnapshot) -> Result<&'a Tree, Error> {
        slot.load(|| self.load_actual())
    }

    /// Rebase a scan on an existing root without moving any files. Both
    /// link paths and their targets are relative to the new inventory.
    pub fn load_actual_into<'a>(
        &self,
        root: &'a mut Tree,
        destination: &Path,
        mut keep: impl FnMut(&Node) -> bool,
    ) -> Result<&'a mut Tree, Error> {
        let owner = root
            .root()
            .ok_or_else(|| Error::new("ENOENT", "Missing root"))?;
        let mut scan = self.load_actual()?;
        let mut inventory = Inventory::with_root_path(destination);
        inventory.scanned_packages = true;
        inventory.add(owner.clone());
        let mut dropped = std::collections::HashSet::new();
        for (loc, node) in scan.inventory.iter() {
            if !loc.is_empty() && !keep(node) {
                dropped.insert(loc.to_owned());
            }
        }
        let omitted = |path: &str| {
            let mut current = path;
            loop {
                if dropped.contains(current) {
                    return true;
                }
                let Some((parent, _)) = current.rsplit_once('/') else {
                    return false;
                };
                current = parent;
            }
        };
        for (loc, node) in scan.inventory.nodes {
            if !loc.is_empty() && !omitted(&loc) && !node.target.as_deref().is_some_and(omitted) {
                inventory.add(node);
            }
        }
        scan.inventory = inventory;
        scan.original = None;
        scan.reload_edges()?;
        *root = scan;
        Ok(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn already_loading() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        let slot = ActualSnapshot::default();
        let gate = Barrier::new(2);
        std::thread::scope(|scope| {
            let task = scope.spawn(|| {
                slot.load(|| {
                    let result = Arborist::new(dir.path()).load_actual();
                    gate.wait();
                    gate.wait();
                    result
                })
                .unwrap()
            });
            gate.wait();
            assert!(slot.get().is_none());
            gate.wait();
            let other = slot.load(|| panic!("duplicate scan")).unwrap();
            assert!(std::ptr::eq(other, task.join().unwrap()));
        });
    }

    #[test]
    fn already_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("root");
        let slot = ActualSnapshot::default();
        assert!(Arborist::new(&path).load_actual_cached(&slot).is_err());
        assert!(slot.get().is_none());
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("package.json"), "{}").unwrap();
        let first = Arborist::new(&path).load_actual_cached(&slot).unwrap();
        std::fs::remove_dir_all(&path).unwrap();
        let second = Arborist::new(&path).load_actual_cached(&slot).unwrap();
        assert!(std::ptr::eq(first, second));
    }
}
