//! Keep a restorable patch beside the newly staged file until reification succeeds.
//! The manifest and lock are staged by publish_mode and remain untouched on reify errors.
use super::{Path, io, msg};
use tempfile::NamedTempFile;

pub(super) fn previous(
    path: &str,
    registered: bool,
    read: io::Result<Vec<u8>>,
) -> Result<Option<NamedTempFile>, String> {
    match read {
        Ok(bytes) if registered => {
            // This is an opaque backup, not a patch to parse. Preserve
            // even invalid UTF-8 and the original permissions on rollback.
            use std::io::Write;
            let mut backup = super::super::install::stage(path, "")?;
            backup.write_all(&bytes).map_err(msg)?;
            Ok(Some(backup))
        }
        Ok(_) => Err(format!("EEXIST: refusing to overwrite {path}")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(msg(e)),
    }
}

pub(super) fn publish(
    path: &Path,
    staged: NamedTempFile,
    original: Option<NamedTempFile>,
    reify: impl FnOnce() -> Result<(), String>,
    remove: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    if original.is_some() {
        staged.persist(path).map_err(msg)?;
    } else {
        staged.persist_noclobber(path).map_err(msg)?;
    }
    let Err(error) = reify() else { return Ok(()) };
    let rollback = if let Some(previous) = original {
        previous.persist(path).map(drop).map_err(|e| e.error)
    } else {
        remove(path)
    };
    if let Err(cause) = rollback {
        return Err(format!(
            "EPATCHROLLBACK: Failed to roll back patch changes:\n  Unable to restore {}: {cause}\nOriginal error: {error}",
            path.display()
        ));
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn read_failure() {
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "cannot inspect patch");
        assert_eq!(
            previous("dep.patch", true, Err(denied)).unwrap_err(),
            "cannot inspect patch"
        );
    }

    // The mocked failures are injected at the same boundaries as npm's fs
    // and Arborist test doubles. File replacement and restoration are real.
    #[test]
    fn reify_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dep.patch");
        let manifest = dir.path().join("package.json");
        let lock = dir.path().join("package-lock.json");
        fs::write(&manifest, "{}\n").unwrap();
        fs::write(&lock, "{}\n").unwrap();
        for cause in [
            "EREIFYROLLBACK: installation rollback failed",
            "EOTHER: reify failed",
            "ESTRICTALLOWSCRIPTS",
        ] {
            let mut file = NamedTempFile::new_in(dir.path()).unwrap();
            file.write_all(b"changes").unwrap();
            let fail_remove = cause == "ESTRICTALLOWSCRIPTS";
            let err = publish(
                &path,
                file,
                None,
                || {
                    assert_eq!(fs::read(&path).unwrap(), b"changes");
                    Err(cause.to_owned())
                },
                |p| {
                    if fail_remove {
                        Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "cannot remove patch",
                        ))
                    } else {
                        fs::remove_file(p)
                    }
                },
            )
            .unwrap_err();
            assert_eq!(fs::read(&manifest).unwrap(), b"{}\n");
            assert_eq!(fs::read(&lock).unwrap(), b"{}\n");
            if fail_remove {
                assert!(err.starts_with(
                    "EPATCHROLLBACK: Failed to roll back patch changes:\n  Unable to restore "
                ));
                assert!(err.contains(".patch: cannot remove patch") && err.contains(cause));
                assert!(path.is_file());
            } else {
                assert_eq!(err, cause);
                assert!(!path.exists());
            }
        }
    }
}
