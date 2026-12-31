//! The logical extractor creates parent directories for nested packages. The
//! physical linked store must retain archive payloads, not these scaffolds.
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(crate) struct Scaffolds(HashSet<PathBuf>);

impl Scaffolds {
    pub(crate) fn record(&mut self, parent: &Path, owner: &Path) -> io::Result<()> {
        debug_assert!(parent.starts_with(owner));
        for dir in parent.ancestors().take_while(|path| *path != owner) {
            match dir.symlink_metadata() {
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    self.0.insert(dir.to_owned());
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub(crate) fn detached(&self, child: &Path) -> io::Result<()> {
        for dir in child
            .ancestors()
            .skip(1)
            .take_while(|d| self.0.contains(*d))
        {
            match fs::remove_dir(dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_children_remove_only_empty_logical_scaffolds() {
        let stage = tempfile::tempdir().unwrap();
        let owner = stage.path().join("owner");
        fs::create_dir(&owner).unwrap();
        let modules = owner.join("node_modules");
        let scope = modules.join("@scope");
        let mut scaffolds = Scaffolds::default();

        // Two nested packages share both freshly created directories.
        scaffolds.record(&scope, &owner).unwrap();
        fs::create_dir_all(&scope).unwrap();
        let sibling = scope.join("sibling");
        fs::write(&sibling, b"payload").unwrap();
        scaffolds.detached(&scope.join("first")).unwrap();
        assert!(sibling.is_file());
        fs::remove_file(&sibling).unwrap();
        scaffolds.detached(&sibling).unwrap();
        assert!(!modules.exists());

        // An archive-provided empty scope or node_modules is real payload.
        fs::create_dir_all(&scope).unwrap();
        let mut scaffolds = Scaffolds::default();
        scaffolds.record(&scope, &owner).unwrap();
        scaffolds.detached(&scope.join("child")).unwrap();
        assert!(scope.is_dir());
        let generated = modules.join("@other");
        scaffolds.record(&generated, &owner).unwrap();
        fs::create_dir(&generated).unwrap();
        scaffolds.detached(&generated.join("child")).unwrap();
        assert!(!generated.exists());
        assert!(scope.is_dir());
    }
}
