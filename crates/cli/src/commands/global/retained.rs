//! A named global update can replace a parent without upgrading its
//! satisfying siblings. Preserve the existing directories and local edits.
use super::{io_error, verify_leaf};
use modpkg_arborist::Tree;
use std::{collections::BTreeMap, fs, path::Path};

pub(super) type Leaves = BTreeMap<String, String>;

/// Only carry ordinary direct leaves. Untracked entries, redirected
/// directories, nested graphs and link ownership need separate planning.
pub(super) fn plan(parent: &Path, prefix: &str, actual: &Tree, ideal: &Tree) -> Option<Leaves> {
    let modules = parent.join("node_modules");
    if !modules.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut leaves = Leaves::new();
    for entry in fs::read_dir(&modules).ok()? {
        let entry = entry.ok()?;
        let key = entry.file_name().into_string().ok()?;
        super::super::link::check(&key).ok()?;
        let location = format!("{prefix}{key}");
        let old = actual.inventory.get(&location)?;
        let new = ideal.inventory.get(&location)?;
        let version = old.version.as_ref()?;
        if old.target.is_some()
            || !old.errors.is_empty()
            || !old.edges_out.is_empty()
            || !new.edges_out.is_empty()
            || !new.package["bin"].is_null()
            || new.edges_in.is_empty()
            || !new.edges_in.iter().all(|(from, name)| {
                ideal
                    .inventory
                    .get(from)
                    .and_then(|node| node.edges_out.get(name))
                    .is_some_and(|edge| edge.prod() && ideal.satisfied_by(edge, old))
            })
            || !verify_leaf(&entry.path(), &key, version).ok()?
        {
            return None;
        }
        leaves.insert(key, version.clone());
    }
    Some(leaves)
}

/// Remove only disposable staged copies, then move the original sibling
/// directories into the new tree. Keep both trees recoverable on rollback.
pub(super) fn publish(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
) -> Result<(), String> {
    publish_with(base, target, source, leaves, |from, to| {
        fs::rename(from, to)
    })
}

fn publish_with(
    base: &Path,
    target: &Path,
    source: &Path,
    leaves: &Leaves,
    mut move_leaf: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let installed = target.join("node_modules");
    let staged = source.join("node_modules");
    for dir in [target, source, &installed, &staged] {
        if !dir.symlink_metadata().map_err(io_error)?.is_dir() {
            return Err("EINVALIDLOCATION: unexpected global subtree".into());
        }
    }
    let mut remaining = leaves.len();
    for entry in fs::read_dir(&installed).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let key = entry
            .file_name()
            .into_string()
            .map_err(|_| "EINVALIDLOCATION")?;
        let version = leaves.get(&key).ok_or("EEXIST: global subtree changed")?;
        if !verify_leaf(&entry.path(), &key, version)? {
            return Err("EEXIST: global subtree changed".into());
        }
        remaining = remaining
            .checked_sub(1)
            .ok_or("EEXIST: global subtree changed")?;
    }
    if remaining != 0 {
        return Err("ENOENT: global subtree changed".into());
    }
    for key in leaves.keys() {
        fs::remove_dir_all(staged.join(key)).map_err(io_error)?;
    }
    let backup = tempfile::tempdir_in(base).map_err(io_error)?;
    let old = backup.path().join("previous");
    fs::rename(target, &old).map_err(io_error)?;
    let mut moved = Vec::with_capacity(leaves.len());
    let mut placed = false;
    let result = (|| {
        fs::rename(source, target)?;
        placed = true;
        for key in leaves.keys() {
            let previous = old.join("node_modules").join(key);
            let current = installed.join(key);
            move_leaf(&previous, &current)?;
            moved.push((previous, current));
        }
        Ok::<_, std::io::Error>(())
    })();
    if let Err(err) = result {
        let recover = || {
            for (previous, current) in moved.into_iter().rev() {
                fs::rename(current, previous)?;
            }
            if placed {
                fs::rename(target, source)?;
            }
            fs::rename(&old, target)
        };
        if let Err(rollback) = recover() {
            return Err(format!(
                "{err}. Rollback failed ({rollback}). Recover files from {}",
                backup.keep().display()
            ));
        }
        return Err(io_error(err));
    }
    backup.close().map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn failing_second_move_restores_parent_and_both_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("installed");
        let source = base.join("staged");
        let mut leaves = Leaves::new();
        for key in ["a", "b"] {
            leaves.insert(key.to_owned(), "1.0.0".to_owned());
            for root in [&target, &source] {
                let leaf = root.join("node_modules").join(key);
                fs::create_dir_all(&leaf).unwrap();
                fs::write(
                    leaf.join("package.json"),
                    json!({"name":key,"version":"1.0.0"}).to_string(),
                )
                .unwrap();
            }
            fs::write(target.join("node_modules").join(key).join("edit"), key).unwrap();
        }
        fs::write(target.join("old"), "old").unwrap();
        fs::write(source.join("new"), "new").unwrap();
        let mut count = 0;
        let err = publish_with(base, &target, &source, &leaves, |from, to| {
            count += 1;
            if count == 2 {
                return Err(std::io::Error::other("failed second move"));
            }
            fs::rename(from, to)
        })
        .unwrap_err();
        assert!(err.contains("failed second move"), "{err}");
        assert_eq!(count, 2);
        assert!(target.join("old").is_file());
        assert!(!target.join("new").exists());
        assert!(source.join("new").is_file());
        for key in leaves.keys() {
            assert_eq!(
                fs::read_to_string(target.join("node_modules").join(key).join("edit")).unwrap(),
                *key
            );
        }
        assert_eq!(fs::read_dir(base).unwrap().count(), 2);
    }
}
