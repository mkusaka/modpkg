//! A lock-only prune never retires an installed package, executable shim or link.
use super::{io_error, retire, selected};
use crate::{Arborist, Error, Flags, Shrinkwrap, Tree};
use std::{fs, io};

impl Arborist {
    /// Publish only lock metadata from the same read-only prune snapshot.
    /// Disk and workspace removal plans are deliberately not accepted here.
    pub fn save_prune_metadata_only(&self, actual: &Tree) -> Result<(), Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        selected::check_modules(&root)?;
        let mut baseline = None;
        let editor = self.prune_lock(&root, actual, &mut baseline)?;
        let loaded_public = baseline.is_some();
        if let Some(editor) = editor.as_ref().filter(|_| !loaded_public) {
            let virtual_lock = Shrinkwrap::from_json(editor.data().clone())?;
            baseline = Some(
                self.read_virtual(virtual_lock, actual.root().map(|node| node.package.clone()))?,
            );
        }
        // With --no-save npm retains the header of the actual public lock.
        // A projection synthesized from manifests is not a saved lock.
        if let Some(ideal) = baseline.as_mut().filter(|_| !self.save) {
            ideal.unsaved_header = Some(if loaded_public {
                ideal
                    .original
                    .as_ref()
                    .map(|lock| lock.header.clone())
                    .unwrap_or_default()
            } else {
                Default::default()
            });
        }
        let public = editor.as_ref().filter(|_| self.save);
        let modules = root.join("node_modules");
        let cache = if modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            let flags = actual.calc_dep_flags(Flags::default());
            let mut ignore: Vec<String> = flags
                .into_iter()
                .filter(|(_, flags)| flags.extraneous)
                .map(|(loc, _)| loc.to_owned())
                .collect();
            ignore.sort();
            baseline
                .as_ref()
                .and_then(|ideal| ideal.pruned_hidden(actual, &ignore))
        } else {
            None
        };
        if let Some(hidden) = cache {
            let path = modules.join(".package-lock.json");
            let paths = match path.symlink_metadata() {
                Ok(meta) if meta.is_file() => vec![path],
                Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
                Ok(_) => {
                    return Err(Error::new(
                        "EINVALIDLOCATION",
                        "hidden lock is not a regular file",
                    ));
                }
                Err(e) => return Err(io_error(e)),
            };
            let reference = fs::read(root.join("package.json")).map_err(io_error)?;
            // Only the single, constructed metadata pathname can be moved;
            // the existing transaction restores it if public lock save fails.
            retire(&root, &paths, public, Some((hidden, reference)))?;
        } else if let Some(editor) = public {
            editor.save(None, None)?;
        }
        Ok(())
    }
}
