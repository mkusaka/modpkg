//! Reify all missing registry requests under a temporary prefix before
//! installing any of them. The caller links only the published paths.
use super::{Config, PackageJson, directory, global_base};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

fn error(err: io::Error) -> String {
    err.to_string()
}

// Journal only new registrations and completed manifest saves. Reused
// links are never recorded. A later error must not remove a replacement.
#[derive(Default)]
pub(super) struct Changes {
    links: Vec<Registration>,
    saved: Vec<Saved>,
}

struct Registration {
    dest: PathBuf,
    source: PathBuf,
    parent: PathBuf,
    bins: Option<(serde_json::Value, bool)>,
}

struct Saved {
    path: PathBuf,
    before: String,
    written: String,
}

impl Registration {
    fn undo(self) -> io::Result<()> {
        let dest = &self.dest;
        if !dest.is_symlink()
            || dest.parent().unwrap().canonicalize()? != self.parent
            || dest.canonicalize()? != self.source
        {
            return Err(io::Error::other("registration changed"));
        }
        if let Some((manifest, global)) = self.bins {
            // Match literal Unix targets or complete Windows launchers.
            let paths = if global {
                modpkg_bin_links::owned_paths(dest, &manifest)?
            } else {
                modpkg_bin_links::owned_local_paths(dest, &manifest)?
            };
            for path in paths {
                fs::remove_file(path)?;
            }
        }
        #[cfg(unix)]
        {
            fs::remove_file(dest)
        }
        #[cfg(windows)]
        {
            fs::remove_dir(dest)
        }
    }
}

impl Saved {
    fn undo(self) -> io::Result<()> {
        use io::Write;
        let meta = self.path.symlink_metadata()?;
        if !meta.is_file() || fs::read_to_string(&self.path)? != self.written {
            return Err(io::Error::other("manifest changed"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        temp.write_all(self.before.as_bytes())?;
        temp.as_file().set_permissions(meta.permissions())?;
        temp.persist(self.path)?;
        Ok(())
    }
}

impl Changes {
    pub(super) fn register(
        &mut self,
        dest: PathBuf,
        source: PathBuf,
        parent: PathBuf,
        bins: Option<(serde_json::Value, bool)>,
    ) {
        self.links.push(Registration {
            dest,
            source,
            parent,
            bins,
        });
    }

    pub(super) fn save(&mut self, mut pkg: PackageJson) -> Result<(), String> {
        if pkg.filename.is_symlink() {
            return Err("Refusing symlinked package.json".into());
        }
        let path = pkg.filename.canonicalize().map_err(error)?;
        let before = fs::read_to_string(&path).map_err(error)?;
        let written = pkg.render()?;
        pkg.save().map_err(error)?;
        if written.trim() != before.trim() {
            self.saved.push(Saved {
                path,
                before,
                written,
            });
        }
        Ok(())
    }
}

pub(super) fn transaction<T>(
    apply: impl FnOnce(&mut Changes) -> Result<T, String>,
) -> Result<T, String> {
    let mut changes = Changes::default();
    apply(&mut changes).map_err(|mut message| {
        for saved in changes.saved.into_iter().rev() {
            let path = saved.path.clone();
            if let Err(err) = saved.undo() {
                message.push_str(&format!(". Could not restore {}: {err}", path.display()));
            }
        }
        for link in changes.links.into_iter().rev() {
            let path = link.dest.clone();
            if let Err(err) = link.undo() {
                message.push_str(&format!(". Could not unlink {}: {err}", path.display()));
            }
        }
        message
    })
}

/// Bin and man links use paths relative to their containing directories.
/// Keep the same layout when moving the owned entries to the real prefix.
fn destination(prefix: &Path, relative: &Path) -> Result<PathBuf, String> {
    let mut dest = prefix.to_owned();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err("EINVALIDLOCATION: invalid staged link".into());
        };
        directory(&dest)?;
        dest.push(name);
    }
    match dest.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(dest),
        Err(e) => Err(error(e)),
        Ok(_) => Err(format!("EEXIST: {}", dest.display())),
    }
}

fn publish(prefix: &Path, staging: &Path, paths: &[PathBuf]) -> Result<(), String> {
    let mut moved = Vec::new();
    for source in paths {
        let place = || {
            let relative = source
                .strip_prefix(staging)
                .map_err(|_| "EINVALIDLOCATION: outside staging prefix")?;
            let target = destination(prefix, relative)?;
            fs::rename(source, &target).map_err(error)?;
            Ok::<_, String>(target)
        };
        match place() {
            Ok(target) => moved.push((source, target)),
            Err(err) => {
                for (original, target) in moved.into_iter().rev() {
                    if let Err(rollback) = fs::rename(&target, original) {
                        return Err(format!(
                            "{err}. Could not roll back {}: {rollback}",
                            target.display()
                        ));
                    }
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

pub(super) fn install<'a>(
    config: &Config,
    project: &Path,
    prefix: &Path,
    requests: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let base = global_base(prefix);
    directory(&base)?;
    let staging = tempfile::tempdir_in(&base).map_err(error)?;
    let stage = global_base(staging.path());
    let mut entries = Vec::new();
    for spec in requests {
        let (name, _) =
            super::super::global::install_for(config, &stage, spec, false, Some(project))?;
        let package = stage.join("node_modules").join(name);
        let manifest = PackageJson::load(&package)?.content;
        entries.extend(modpkg_bin_links::owned_paths(&package, &manifest).map_err(error)?);
        entries.push(package);
    }
    publish(prefix, staging.path(), &entries)
}

#[test]
fn late_conflict_keeps_existing_entries_and_retires_only_new_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let stage = tmp.path().join("stage");
    let prefix = tmp.path().join("prefix");
    fs::create_dir_all(stage.join("lib/node_modules/a")).unwrap();
    fs::create_dir_all(stage.join("bin")).unwrap();
    fs::create_dir_all(prefix.join("bin")).unwrap();
    fs::write(prefix.join("bin/b"), "foreign").unwrap();
    fs::write(stage.join("bin/a"), "owned").unwrap();
    fs::write(stage.join("bin/b"), "staged").unwrap();
    let paths = ["bin/a", "lib/node_modules/a", "bin/b"].map(|p| stage.join(p));
    assert!(
        publish(&prefix, &stage, &paths)
            .unwrap_err()
            .contains("EEXIST")
    );
    assert_eq!(fs::read_to_string(prefix.join("bin/b")).unwrap(), "foreign");
    assert!(paths.iter().all(|p| p.exists()));
    assert!(!prefix.join("bin/a").exists());
    assert!(!prefix.join("lib/node_modules/a").exists());
}

#[test]
fn late_error_restores_original_bytes_unless_manifest_changed_again() {
    let before = "{\r\n\t\"name\": \"root\"\r\n}\r\n";
    let foreign = r#"{"name":"replacement"}"#;
    for replaced in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("package.json");
        fs::write(&path, before).unwrap();
        let err = transaction(|changes| {
            let mut pkg = PackageJson::load(tmp.path())?;
            pkg.content["version"] = serde_json::json!("1.0.0");
            changes.save(pkg)?;
            assert_ne!(fs::read_to_string(&path).unwrap(), before);
            if replaced {
                fs::write(&path, foreign).unwrap();
            }
            Err::<(), _>("late conflict".into())
        })
        .unwrap_err();
        assert!(err.starts_with("late conflict"));
        assert_eq!(err.contains("manifest changed"), replaced);
        let expected = if replaced { foreign } else { before };
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}
