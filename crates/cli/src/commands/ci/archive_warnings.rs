//! Keep archive diagnostics relative until reification publishes the tree.
use modpkg_pacote::ArchiveConflict::{self, DirectoryBlocksFile, FileBlocksDirectory};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, OnceLock},
};

type Conflicts = BTreeMap<String, Vec<ArchiveConflict>>;

#[derive(Default)]
pub(super) struct Pending(OnceLock<Mutex<Conflicts>>);

impl Pending {
    // Bundle inspection and patch retries can extract a location more than
    // once. Replace its prior result, without locking on clean installs.
    pub(super) fn record(&self, location: &str, conflicts: Vec<ArchiveConflict>) {
        if conflicts.is_empty() && self.0.get().is_none() {
            return;
        }
        let mut pending = self
            .0
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if conflicts.is_empty() {
            pending.remove(location);
        } else {
            pending.insert(location.to_owned(), conflicts);
        }
    }

    pub(super) fn emit(self, cwd: &Path, tree: &modpkg_arborist::Tree) {
        let Some(pending) = self.0.into_inner() else {
            return;
        };
        let pending = pending.into_inner().unwrap_or_else(|e| e.into_inner());
        for (location, conflicts) in pending {
            if tree.inventory.get(&location).is_some_and(|n| !n.inert()) {
                let root = cwd.join(location);
                for conflict in conflicts {
                    eprintln!("mod warn tar TAR_ENTRY_ERROR {}", detail(&root, conflict));
                }
            }
        }
    }
}

fn detail(root: &Path, conflict: ArchiveConflict) -> String {
    let (message, path) = match conflict {
        FileBlocksDirectory(path) => ("EEXIST: file already exists, mkdir", path),
        DirectoryBlocksFile(path) => ("ENOTEMPTY: directory not empty, rmdir", path),
        ArchiveConflict::ExcessiveDepth => return "path excessively deep".into(),
    };
    let mut line = format!("{message} '{}'", root.join(path).display());
    line.retain(|c| !c.is_control());
    crate::utils::error_message::redact(&line).into_owned()
}

// npm/cli 7acc3775, node-tar unpack.js CHECKPATH and pacote #tarxOptions.
#[test]
fn excessive_depth_warning_omits_the_path() {
    assert_eq!(
        detail(Path::new("project"), ArchiveConflict::ExcessiveDepth),
        "path excessively deep"
    );
}

#[test]
fn retries_replace_warnings_by_install_location() {
    let pending = Pending::default();
    pending.record("node_modules/a", Vec::new());
    assert!(pending.0.get().is_none());
    for _ in 0..2 {
        for name in ["node_modules/a", "node_modules/b", "node_modules/skipped"] {
            pending.record(name, vec![FileBlocksDirectory("file".into())]);
        }
    }
    pending.record("node_modules/skipped", Vec::new());
    pending.record("node_modules/b", vec![DirectoryBlocksFile("dir".into())]);
    let mut saved = pending.0.into_inner().unwrap().into_inner().unwrap();
    assert_eq!(saved.len(), 2);
    for (name, path, reason) in [
        ("a", "file", "EEXIST: file already exists, mkdir"),
        ("b", "dir", "ENOTEMPTY: directory not empty, rmdir"),
    ] {
        let location = format!("node_modules/{name}");
        let root = Path::new("project").join(&location);
        let conflicts = saved.remove(&location).unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(
            detail(&root, conflicts.into_iter().next().unwrap()),
            format!("{reason} '{}'", root.join(path).display())
        );
    }
}
