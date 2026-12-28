//! Small dependency transitions in a flat registry tree. Every retained
//! payload must match a private SRI-verified snapshot before skipping extraction.
use super::{
    check_supported, io_error, read_manifest, valid_part, Arborist, Error, Flags, IndexSet, Node,
    Tree,
};
use indexmap::IndexMap;
use rustix::fs::{open, renameat_with, Mode, OFlags, RenameFlags};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const LOCK: &str = ".package-lock.json";
// Publication pins one directory descriptor per changed package. Larger
// installations use ordinary staging with a bounded number of open files.
const MAX_EDITS: usize = 16;

#[derive(PartialEq, Eq)]
struct Stamp(u64, u64, i64, i64);

fn metadata_stamp(meta: &fs::Metadata) -> Stamp {
    Stamp(meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

fn stamp(path: &Path) -> Option<Stamp> {
    path.symlink_metadata().ok().as_ref().map(metadata_stamp)
}

// Record each path once, including directory modes and replacement identity.
// Contents are still checked against the independently verified archive.
fn record_payload(root: &Path, stamps: &mut BTreeMap<PathBuf, Stamp>) -> Option<()> {
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        if !dir.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        for item in dir.read_dir().ok()? {
            let item = item.ok()?;
            let file = item.path();
            let meta = item.metadata().ok()?;
            if item.file_name() == "node_modules" {
                return None;
            }
            if meta.is_dir() {
                pending.push(file.clone());
            } else if !meta.is_file() || meta.nlink() != 1 {
                return None;
            }
            stamps.insert(file, metadata_stamp(&meta));
        }
    }
    Some(())
}

fn top_level(name: &str) -> bool {
    if let Some(scoped) = name.strip_prefix('@') {
        return scoped
            .split_once('/')
            .is_some_and(|(scope, leaf)| valid_part(scope) && valid_part(leaf));
    }
    valid_part(name)
}

// A retained scope is a structural directory, never an installation target.
// Reject redirects, empty scopes and unaccounted children before comparison.
fn installed_packages(
    current: &Path,
    stamps: &mut BTreeMap<PathBuf, Stamp>,
) -> Option<BTreeSet<String>> {
    let mut entries = BTreeSet::new();
    for name in names(current)? {
        if name == LOCK {
            continue;
        }
        let Some(scope) = name.strip_prefix('@') else {
            entries.insert(name);
            continue;
        };
        if !valid_part(scope) {
            return None;
        }
        let path = current.join(&name);
        let metadata = path.symlink_metadata().ok()?;
        if !metadata.is_dir() || metadata.mode() & 0o7777 != 0o755 {
            return None;
        }
        let children = names(&path)?;
        if children.is_empty() {
            return None;
        }
        stamps.insert(path, metadata_stamp(&metadata));
        for child in children {
            if !valid_part(&child) {
                return None;
            }
            entries.insert(format!("{name}/{child}"));
        }
    }
    Some(entries)
}

fn verified_payload(node: &Node, path: &Path, verify: &super::VerifyContent<'_>) -> Option<()> {
    let mut content = verify(node)?;
    let pin = modpkg_ssri::Integrity::parse(node.package["integrity"].as_str()?).ok()?;
    content.check_pin(&pin).ok()?;
    if !modpkg_pacote::extracted::matches_install(content, path).ok()? {
        return None;
    }
    let pkg = read_manifest(path).ok()?;
    check_supported(&pkg).ok()?;
    (plain(&pkg) && pkg["name"] == node.name && pkg["version"] == node.package["version"])
        .then_some(())
}

fn plain(pkg: &Value) -> bool {
    [
        "bin",
        "scripts",
        "dependencies",
        "optionalDependencies",
        "peerDependencies",
        "peerDependenciesMeta",
        "bundledDependencies",
        "bundleDependencies",
        "patched",
        "hasInstallScript",
        "inBundle",
        "packageExtensionsApplied",
        "link",
    ]
    .iter()
    .all(|key| pkg[*key].is_null())
}

fn names(path: &Path) -> Option<BTreeSet<String>> {
    path.read_dir()
        .ok()?
        .map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect()
}

// Keep the original descriptors live so a replacement cannot reuse the
// same inode. Never send an unrelated directory to stage cleanup on rollback.
fn pin(parent: &std::os::fd::OwnedFd, name: &str, directory: bool) -> Result<fs::File, Error> {
    let descriptor =
        rustix::fs::openat(parent, name, OFlags::PATH | OFlags::NOFOLLOW, Mode::empty())
            .map_err(|e| io_error(e.into()))?;
    let file = fs::File::from(descriptor);
    let meta = file.metadata().map_err(io_error)?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(Error::new("ESTALE", "Unexpected incremental entry type"));
    }
    Ok(file)
}

fn same_entry(parent: &std::os::fd::OwnedFd, name: &str, original: &fs::File) -> bool {
    let id = |f: &fs::File| f.metadata().ok().map(|m| (m.dev(), m.ino()));
    original.metadata().is_ok_and(|m| {
        pin(parent, name, m.is_dir()).is_ok_and(|current| id(&current) == Some((m.dev(), m.ino())))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Add,
    Retire,
}

pub(super) struct Plan {
    edits: BTreeMap<String, Edit>,
    stamps: BTreeMap<PathBuf, Stamp>,
}

impl Plan {
    pub(super) fn prepare(
        arb: &Arborist,
        tree: &Tree,
        flags: &IndexMap<&str, Flags>,
        inert: &IndexSet<String>,
        verify: &super::VerifyContent<'_>,
        batch_size: usize,
    ) -> Option<Self> {
        let root = &tree.root()?.package;
        if arb.frozen_locations.is_some()
            || arb.patch_policy.is_some()
            || arb.global_install
            || arb.extension_run.is_some()
            || !arb.retained_links.is_empty()
            || !root["patchedDependencies"].is_null()
            || !root["packageExtensions"].is_null()
            || tree.inventory.iter().len() < 3
        {
            return None;
        }
        let current = arb.path.join("node_modules");
        let mut stamps = BTreeMap::new();
        stamps.insert(current.clone(), stamp(&current)?);
        let hidden = current.join(LOCK);
        let metadata = hidden.symlink_metadata().ok()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return None;
        }
        stamps.insert(hidden.clone(), stamp(&hidden)?);
        let mut entries = installed_packages(&current, &mut stamps)?;
        let mut previous = IndexSet::new();
        let mut retained = Vec::new();
        let mut edits = BTreeMap::new();
        let mut removed = 0;
        for (loc, node) in tree.inventory.iter().filter(|(loc, _)| !loc.is_empty()) {
            let name = &node.name;
            let dev = &root["devDependencies"][name];
            let prod = &root["dependencies"][name];
            let version = node.package["version"].as_str()?;
            let request = match (dev, prod) {
                (Value::String(spec), Value::Null) | (Value::Null, Value::String(spec)) => spec,
                _ => return None,
            };
            if !top_level(name)
                || loc != format!("node_modules/{name}")
                || node.target.is_some()
                || node.package_name() != name.as_str()
                || node.registry_names.as_slice() != std::slice::from_ref(name)
                || !plain(&node.package)
                || !node.package["integrity"].as_str()?.starts_with("sha512-")
                || !node.errors.is_empty()
                || flags[loc].optional
                || (request != version && !modpkg_node_semver::satisfies(version, request))
            {
                return None;
            }
            let present = entries.remove(name);
            let omitted = inert.contains(loc);
            if !present {
                previous.insert(loc.to_owned());
            } else {
                let path = current.join(name);
                if !path.symlink_metadata().ok()?.is_dir() {
                    return None;
                }
                stamps.insert(path.clone(), stamp(&path)?);
                retained.push((node, path));
            }
            if present == omitted {
                // Missing direct dependencies can be added by the ordinary
                // extractor. Only declared dev dependencies can be retired.
                // Both directions share one descriptor and edit budget.
                if name.starts_with('@') || (present && dev.is_null()) || edits.len() >= MAX_EDITS {
                    return None;
                }
                let change = if present {
                    removed += 1;
                    Edit::Retire
                } else {
                    Edit::Add
                };
                if edits.insert(name.clone(), change).is_some() {
                    return None;
                }
            }
        }
        if edits.is_empty() || !entries.is_empty() || retained.len() <= removed {
            return None;
        }
        let old: Value = serde_json::from_slice(&fs::read(hidden).ok()?).ok()?;
        if old != tree.hidden_lockfile_for(flags, &previous).ok()? {
            return None;
        }
        for (_, path) in &retained {
            record_payload(path, &mut stamps)?;
        }
        // Keep matching read-only and drain every worker before publication
        // or the ordinary staging path. An unverifiable file requires a
        // fresh extraction, just like an unavailable registry snapshot.
        let mut scheduler = super::scheduler::Scheduler::verification(batch_size);
        for batch in retained.chunks(batch_size) {
            let checked = scheduler.run(batch, &|node, path| {
                verified_payload(node, path, verify)
                    .ok_or_else(|| Error::new("ESTALE", &node.location))
            });
            if checked.iter().any(Result::is_err) {
                return None;
            }
        }
        Some(Self { edits, stamps })
    }

    pub(super) fn retains(&self, location: &str) -> bool {
        location
            .strip_prefix("node_modules/")
            .is_some_and(|name| !self.edits.contains_key(name))
    }

    pub(super) fn publish(
        self,
        current: &Path,
        staged: &Path,
        finish: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut expected = BTreeSet::from([LOCK.to_owned()]);
        for (name, edit) in &self.edits {
            if *edit == Edit::Add {
                expected.insert(name.clone());
            }
        }
        let stale = || Error::new("ESTALE", "Incremental installation changed during staging");
        let directory = |path: &Path| {
            open(
                path,
                OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY,
                Mode::empty(),
            )
            .map_err(|e| io_error(e.into()))
        };
        let live = directory(current)?;
        let source = directory(staged)?;
        let next = pin(&source, LOCK, false)?;
        let prior = pin(&live, LOCK, false)?;
        // Pin every source before the first rename, including staged
        // additions and any existing dev packages about to be retired.
        let packages = self
            .edits
            .iter()
            .map(|(name, &edit)| {
                let origin = match edit {
                    Edit::Add => &source,
                    Edit::Retire => &live,
                };
                pin(origin, name, true).map(|file| (name.as_str(), edit, file))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        if names(staged).as_ref() != Some(&expected)
            || self
                .stamps
                .iter()
                .any(|(path, old)| stamp(path).as_ref() != Some(old))
        {
            return Err(stale());
        }
        // Keep retired data outside the ordinary stage. A failed rollback
        // must never allow the stage destructor to delete the previous tree.
        let saved = tempfile::Builder::new()
            .prefix(".modpkg-restore-")
            .tempdir_in(current.parent().ok_or_else(stale)?)
            .map_err(io_error)?;
        let backup = directory(saved.path())?;
        let exclusive = RenameFlags::NOREPLACE;
        renameat_with(&source, LOCK, &backup, LOCK, exclusive).map_err(|e| io_error(e.into()))?;
        let endpoints = |edit| match edit {
            Edit::Add => (&source, &live),
            Edit::Retire => (&live, &backup),
        };
        let exchange = || renameat_with(&backup, LOCK, &live, LOCK, RenameFlags::EXCHANGE);
        let mut moved = 0;
        let mut committed = false;
        let result = (|| {
            for (index, (name, edit, package)) in packages.iter().enumerate() {
                let (from, to) = endpoints(*edit);
                let name = *name;
                if !same_entry(from, name, package) {
                    return Err(stale());
                }
                renameat_with(from, name, to, name, exclusive).map_err(|e| io_error(e.into()))?;
                moved = index + 1;
            }
            if !same_entry(&live, LOCK, &prior) || !same_entry(&backup, LOCK, &next) {
                return Err(stale());
            }
            exchange().map_err(|e| io_error(e.into()))?;
            committed = true;
            finish()
        })();
        if let Err(cause) = result {
            let lock_error = committed
                && (!same_entry(&live, LOCK, &next)
                    || !same_entry(&backup, LOCK, &prior)
                    || exchange().is_err());
            // Continue restoring earlier moves after a later conflict.
            let mut package_error = false;
            for (name, edit, package) in packages[..moved].iter().rev() {
                let (from, to) = endpoints(*edit);
                let name = *name;
                if !same_entry(to, name, package)
                    || renameat_with(to, name, from, name, exclusive).is_err()
                {
                    package_error = true;
                }
            }
            if lock_error || package_error {
                return Err(Error::new(
                    "EREIFYROLLBACK",
                    format!(
                    "Failed to restore incremental installation. Recovery directory: {}. Cause: {}",
                    saved.keep().display(), cause
                ),
                ));
            }
            return Err(cause);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(adding: bool) -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join("node_modules");
        let staged = root.path().join("stage");
        for path in [&current, &staged] {
            fs::create_dir(path).unwrap();
        }
        fs::write(current.join(LOCK), "previous").unwrap();
        fs::write(staged.join(LOCK), "next").unwrap();
        let package = if adding { &staged } else { &current }.join("development");
        fs::create_dir(&package).unwrap();
        fs::write(package.join("asset"), "payload").unwrap();
        let plan = Plan {
            edits: BTreeMap::from([(
                "development".to_owned(),
                if adding { Edit::Add } else { Edit::Retire },
            )]),
            stamps: BTreeMap::from([(current.clone(), stamp(&current).unwrap())]),
        };
        (root, current, staged, plan)
    }

    fn pair(adding: bool) -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let (root, current, staged, mut plan) = fixture(adding);
        let parent = if adding { &staged } else { &current };
        fs::create_dir(parent.join("second")).unwrap();
        fs::write(parent.join("second/asset"), "two").unwrap();
        plan.edits.insert(
            "second".into(),
            if adding { Edit::Add } else { Edit::Retire },
        );
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        (root, current, staged, plan)
    }

    fn mixed(added: &str) -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let (root, current, staged, mut plan) = fixture(false);
        fs::create_dir(current.join("stable")).unwrap();
        fs::write(current.join("stable/asset"), "kept").unwrap();
        fs::create_dir(staged.join(added)).unwrap();
        fs::write(staged.join(added).join("asset"), "installed").unwrap();
        plan.edits.insert(added.into(), Edit::Add);
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        assert!(plan.retains("node_modules/stable"));
        assert!(!plan.retains("node_modules/development"));
        assert!(!plan.retains(&format!("node_modules/{added}")));
        (root, current, staged, plan)
    }

    #[test]
    fn mixed_edits_commit_one_hidden_lock_and_preserve_the_untouched_package() {
        let (root, current, staged, plan) = mixed("production");
        let original = current.join("stable/asset").metadata().unwrap().ino();
        let next = staged.join(LOCK).metadata().unwrap().ino();
        plan.publish(&current, &staged, || Ok(())).unwrap();
        assert_eq!(
            names(&current).unwrap(),
            BTreeSet::from([LOCK.into(), "production".into(), "stable".into()])
        );
        assert_eq!(current.join(LOCK).metadata().unwrap().ino(), next);
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
        assert_eq!(
            current.join("stable/asset").metadata().unwrap().ino(),
            original
        );
        assert_eq!(
            fs::read_to_string(current.join("production/asset")).unwrap(),
            "installed"
        );
        assert_eq!(names(root.path()).unwrap().len(), 2);
    }

    #[test]
    fn interrupted_mixed_edits_reverse_both_directions_in_either_order() {
        for added in ["added-first", "production"] {
            let (root, current, staged, plan) = mixed(added);
            let paths = [
                current.join(LOCK),
                current.join("development/asset"),
                current.join("stable/asset"),
                staged.join(added).join("asset"),
            ];
            let snapshot = || {
                paths
                    .each_ref()
                    .map(|path| (path.metadata().unwrap().ino(), fs::read(path).unwrap()))
            };
            let before = snapshot();
            let failure = plan.publish(&current, &staged, || {
                assert!(!current.join("development").exists());
                assert!(current.join(added).join("asset").is_file());
                assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
                Err(Error::new("EINTR", "interrupted mixed publication"))
            });
            assert_eq!(failure.unwrap_err().code, "EINTR");
            assert_eq!(snapshot(), before);
            assert!(!current.join(added).exists());
            assert_eq!(names(root.path()).unwrap().len(), 2);
        }
    }

    #[test]
    fn a_mixed_addition_collision_restores_an_already_retired_package() {
        let (_root, current, staged, mut plan) = mixed("production");
        let original = current.join("development/asset").metadata().unwrap().ino();
        fs::create_dir(current.join("production")).unwrap();
        fs::write(current.join("production/foreign"), "unowned").unwrap();
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        let result = plan.publish(&current, &staged, || panic!("unexpected commit"));
        assert_eq!(result.unwrap_err().code, "EIO");
        assert_eq!(
            current.join("development/asset").metadata().unwrap().ino(),
            original
        );
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert_eq!(
            fs::read_to_string(current.join("production/foreign")).unwrap(),
            "unowned"
        );
        assert_eq!(
            fs::read_to_string(staged.join("production/asset")).unwrap(),
            "installed"
        );
    }

    #[test]
    fn second_move_failure_undoes_the_first_without_replacing_the_collision() {
        let (_root, current, staged, mut plan) = pair(true);
        fs::create_dir(current.join("second")).unwrap();
        fs::write(current.join("second/unowned"), "outside").unwrap();
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        let previous = current.join(LOCK).metadata().unwrap().ino();
        let err = plan
            .publish(&current, &staged, || panic!("unexpected commit"))
            .unwrap_err();
        assert_eq!(err.code, "EIO");
        assert_eq!(current.join(LOCK).metadata().unwrap().ino(), previous);
        assert_eq!(
            fs::read_to_string(current.join("second/unowned")).unwrap(),
            "outside"
        );
        assert!(!current.join("development").exists());
        assert_eq!(
            fs::read_to_string(staged.join("development/asset")).unwrap(),
            "payload"
        );
        assert_eq!(
            fs::read_to_string(staged.join("second/asset")).unwrap(),
            "two"
        );
    }

    #[test]
    fn rollback_attempts_every_retired_package_even_after_a_conflict() {
        let (root, current, staged, plan) = pair(false);
        let first = current.join("development/asset").metadata().unwrap().ino();
        let result = plan.publish(&current, &staged, || {
            assert!(!current.join("development").exists());
            assert!(!current.join("second").exists());
            fs::create_dir(current.join("second")).unwrap();
            fs::write(current.join("second/unowned"), "outside").unwrap();
            Err(Error::new("EINTR", "interrupted"))
        });
        assert_eq!(result.unwrap_err().code, "EREIFYROLLBACK");
        assert_eq!(
            current.join("development/asset").metadata().unwrap().ino(),
            first
        );
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert_eq!(
            fs::read_to_string(current.join("second/unowned")).unwrap(),
            "outside"
        );
        let saved = root
            .path()
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".modpkg-restore-")
            })
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(saved.join("second/asset")).unwrap(),
            "two"
        );
    }

    #[test]
    fn a_scope_can_only_be_retained_beneath_a_real_parent() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        for name in ["@scope/", "@scope", "@scope/../x", "@s/a/b", "@/pkg", "a/b"] {
            assert!(!top_level(name), "{name}");
        }
        assert!(top_level("@scope/pkg"));
        let root = tempfile::tempdir().unwrap();
        let scope = root.path().join("@scope");
        fs::create_dir_all(scope.join("pkg")).unwrap();
        fs::set_permissions(&scope, fs::Permissions::from_mode(0o755)).unwrap();
        let mut stamps = BTreeMap::new();
        assert_eq!(
            installed_packages(root.path(), &mut stamps).unwrap(),
            BTreeSet::from(["@scope/pkg".to_owned()])
        );
        assert!(stamps.contains_key(&scope));
        let external = tempfile::tempdir().unwrap();
        fs::create_dir(external.path().join("pkg")).unwrap();
        fs::remove_dir_all(&scope).unwrap();
        symlink(external.path(), &scope).unwrap();
        assert!(installed_packages(root.path(), &mut stamps).is_none());
        assert!(external.path().join("pkg").is_dir());
    }

    #[test]
    fn payload_inventory_includes_subdirectories_but_never_follows_links() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("lib/data");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("asset"), "original").unwrap();
        let mut seen = BTreeMap::new();
        assert!(record_payload(root.path(), &mut seen).is_some());
        assert_eq!(seen.len(), 3);
        assert!(seen.contains_key(&nested));
        assert!(seen.contains_key(&nested.join("asset")));
        for name in ["file-link", "directory-link", "hard-link", "node_modules"] {
            let child = nested.join(name);
            match name {
                "file-link" => std::os::unix::fs::symlink("asset", &child).unwrap(),
                "directory-link" => std::os::unix::fs::symlink(root.path(), &child).unwrap(),
                "hard-link" => fs::hard_link(nested.join("asset"), &child).unwrap(),
                _ => fs::create_dir(&child).unwrap(),
            }
            assert!(record_payload(root.path(), &mut BTreeMap::new()).is_none());
            if name == "node_modules" {
                fs::remove_dir(&child).unwrap();
            } else {
                fs::remove_file(&child).unwrap();
            }
        }
    }

    #[test]
    fn interrupted_build_restores_the_same_package_and_hidden_lock() {
        for adding in [true, false] {
            let (root, current, staged, plan) = fixture(adding);
            let original = if adding { &staged } else { &current }.join("development/asset");
            let inode = original.metadata().unwrap().ino();
            let lock = current.join(LOCK);
            let lock_inode = lock.metadata().unwrap().ino();
            let failure = plan
                .publish(&current, &staged, || {
                    assert_eq!(current.join("development").exists(), adding);
                    assert_eq!(fs::read_to_string(&lock).unwrap(), "next");
                    Err(Error::new("EINTR", "interrupted"))
                })
                .unwrap_err();
            assert_eq!(failure.code, "EINTR");
            assert_eq!(lock.metadata().unwrap().ino(), lock_inode);
            assert_eq!(fs::read_to_string(lock).unwrap(), "previous");
            assert_eq!(original.metadata().unwrap().ino(), inode);
            assert_eq!(fs::read_to_string(original).unwrap(), "payload");
            assert_eq!(current.join("development").exists(), !adding);
            assert_eq!(root.path().read_dir().unwrap().count(), 2);
        }
    }

    #[test]
    fn a_rollback_collision_preserves_the_retired_directory_for_recovery() {
        let (root, current, staged, plan) = fixture(false);
        let failure = plan
            .publish(&current, &staged, || {
                fs::create_dir(current.join("development")).unwrap();
                Err(Error::new("EINTR", "interrupted"))
            })
            .unwrap_err();
        assert_eq!(failure.code, "EREIFYROLLBACK");
        let saved = root
            .path()
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".modpkg-restore-")
            })
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(saved.join("development/asset")).unwrap(),
            "payload"
        );
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
    }

    #[test]
    fn an_unrelated_replacement_cannot_be_discarded_during_rollback() {
        let (root, current, staged, plan) = fixture(true);
        let failure = plan
            .publish(&current, &staged, || {
                fs::rename(current.join(LOCK), root.path().join("exchanged")).unwrap();
                fs::write(current.join(LOCK), "concurrent").unwrap();
                fs::rename(current.join("development"), root.path().join("moved")).unwrap();
                fs::create_dir(current.join("development")).unwrap();
                fs::write(current.join("development/foreign"), "foreign").unwrap();
                Err(Error::new("EINTR", "interrupted"))
            })
            .unwrap_err();
        assert_eq!(failure.code, "EREIFYROLLBACK");
        assert_eq!(
            fs::read_to_string(current.join(LOCK)).unwrap(),
            "concurrent"
        );
        assert_eq!(
            fs::read_to_string(current.join("development/foreign")).unwrap(),
            "foreign"
        );
        let saved = root
            .path()
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".modpkg-restore-")
            })
            .unwrap()
            .path();
        assert_eq!(fs::read_to_string(saved.join(LOCK)).unwrap(), "previous");
    }

    #[test]
    fn changed_installation_cannot_publish_a_stale_plan() {
        let (root, current, staged, plan) = fixture(true);
        fs::rename(&current, root.path().join("old")).unwrap();
        fs::create_dir(&current).unwrap();
        fs::write(current.join(LOCK), "previous").unwrap();
        let result = plan.publish(&current, &staged, || panic!("stale transaction"));
        assert_eq!(result.unwrap_err().code, "ESTALE");
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert!(!current.join("development").exists());
    }
}
