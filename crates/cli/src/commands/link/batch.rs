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
