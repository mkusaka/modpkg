//! Filesystem rollback regressions based on test/arborist/rebuild.js:1226
//! and :1643. The Rust transaction retires complete node_modules directories,
//! so failure injection and path checks use those transaction boundaries.
use super::publish;
use crate::Error;
use std::{collections::BTreeSet, fs, path::Path};

fn populate(root: &Path, marker: &str) {
    let dir = root.join("node_modules");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(marker), marker).unwrap();
}

fn backup(root: &Path) -> std::path::PathBuf {
    root.join(format!(".modpkg-backup-{}", std::process::id()))
}

fn rejected() -> Result<(), Error> {
    Err(Error::new("ESTRICTALLOWSCRIPTS", "review required"))
}

fn symlink(target: &Path, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, path).unwrap();
}

#[test]
fn cannot_remove_new_link_after_staging_destination_is_recreated() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join("stage");
    let target = root.join("dep");
    fs::create_dir(&target).unwrap();
    fs::create_dir_all(stage.join("node_modules")).unwrap();
    symlink(&target, &stage.join("node_modules/dep"));
    let err = publish(root, &stage, &BTreeSet::new(), || {
        assert!(root.join("node_modules/dep").is_symlink());
        // A rename would replace this empty directory on POSIX.
        fs::create_dir(stage.join("node_modules")).unwrap();
        rejected()
    })
    .unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    let prefix = "Failed to restore the previous installation:\n  Failed to remove ";
    assert!(err.message.starts_with(prefix));
    let cause = "Cause (ESTRICTALLOWSCRIPTS): review required";
    assert!(err.message.contains(cause));
    assert!(root.join("node_modules/dep").is_symlink());
    assert!(!stage.join("node_modules/dep").exists());
}

#[test]
fn reports_every_failed_restore_and_continues_with_other_members() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join("stage");
    let members = BTreeSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()]);
    for name in ["", "a", "b", "c"] {
        populate(&root.join(name), "old");
        populate(&stage.join(name), "new");
    }
    let err = publish(root, &stage, &members, || {
        for name in ["a", "b"] {
            let path = root.join(name);
            fs::rename(backup(&path), path.join("saved")).unwrap();
        }
        rejected()
    })
    .unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    assert_eq!(err.message.matches("\n  Failed to restore ").count(), 2);
    let cause = "Cause (ESTRICTALLOWSCRIPTS): review required";
    assert!(err.message.contains(cause));
    for name in ["a", "b"] {
        let path = root.join(name);
        let modules = path.join("node_modules").canonicalize().unwrap();
        let failure = format!("Failed to restore {} from ", modules.display());
        assert!(err.message.contains(&failure), "{err}");
        assert!(path.join("saved/old").is_file());
        assert!(modules.join("new").is_file());
    }
    for name in ["", "c"] {
        let modules = root.join(name).join("node_modules");
        assert!(modules.join("old").is_file());
        assert!(!modules.join("new").exists());
    }
}

#[test]
fn never_restore_a_symlink_as_the_previous_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join("stage");
    let unrelated = tempfile::tempdir().unwrap();
    populate(root, "old");
    populate(&stage, "new");
    let err = publish(root, &stage, &BTreeSet::new(), || {
        fs::rename(backup(root), root.join("saved")).unwrap();
        symlink(unrelated.path(), &backup(root));
        rejected()
    })
    .unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    assert!(!root.join("node_modules").is_symlink());
    assert!(root.join("node_modules/new").is_file());
    assert!(root.join("saved/old").is_file());
    assert!(backup(root).is_symlink());
}

#[test]
fn changed_workspace_stage_cannot_redirect_a_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join("stage");
    let unrelated = tempfile::tempdir().unwrap();
    let members = BTreeSet::from(["a".to_owned()]);
    populate(&root.join("a"), "old");
    populate(&stage.join("a"), "new");
    let err = publish(root, &stage, &members, || {
        fs::remove_dir(stage.join("a")).unwrap();
        symlink(unrelated.path(), &stage.join("a"));
        rejected()
    })
    .unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    assert!(!unrelated.path().join("node_modules").exists());
    assert!(backup(&root.join("a")).join("old").is_file());
    assert!(root.join("a/node_modules/new").is_file());
}

#[test]
fn unexpected_current_directory_survives_a_failed_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join("stage");
    fs::create_dir(&stage).unwrap();
    populate(root, "old");
    let err = publish(root, &stage, &BTreeSet::new(), || {
        fs::create_dir(root.join("node_modules")).unwrap();
        rejected()
    })
    .unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    assert!(backup(root).join("old").is_file());
    assert!(!root.join("node_modules/old").exists());
}

// npm/cli rebuild.js:1156, "restoration fails". npm retires a single
// link. This transaction retires its enclosing node_modules directory.
#[test]
fn failed_upgrade_preserves_retired_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join("stage");
    let old = root.join("previous");
    let new = root.join("upgrade");
    let link = root.join("node_modules/dep");
    fs::create_dir(&old).unwrap();
    fs::create_dir(&new).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::create_dir_all(stage.join("node_modules")).unwrap();
    symlink(&old, &link);
    symlink(&new, &stage.join("node_modules/dep"));
    let original = link.read_link().unwrap();
    let manifest = root.join("package.json");
    let lock = root.join("package-lock.json");
    let before = r#"{"name":"project","dependencies":{"dep":"1.0.0"}}"#;
    let data = r#"{"lockfileVersion":3,"packages":{"node_modules/dep":{"version":"1.0.0"}}}"#;
    fs::write(&manifest, before).unwrap();
    fs::write(&lock, data).unwrap();
    let err = publish(root, &stage, &BTreeSet::new(), || {
        assert_eq!(link.canonicalize().unwrap(), new.canonicalize().unwrap());
        // The new installation cannot move back to its original staging
        // directory, so the retired link must remain available for recovery.
        fs::create_dir(stage.join("node_modules")).unwrap();
        rejected()
    })
    .unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    assert!(err.message.contains("ESTRICTALLOWSCRIPTS"));
    assert_eq!(backup(root).join("dep").read_link().unwrap(), original);
    assert_eq!(fs::read_to_string(manifest).unwrap(), before);
    assert_eq!(fs::read_to_string(lock).unwrap(), data);
}

struct Failure {
    fail_on: usize,
    calls: usize,
    warnings: Vec<(std::path::PathBuf, String)>,
}

impl super::Publication for Failure {
    fn rename(&mut self, source: &Path, target: &Path) -> std::io::Result<()> {
        self.calls += 1;
        if self.calls == self.fail_on {
            return Err(std::io::Error::other("rename fail"));
        }
        fs::rename(source, target)
    }

    fn remove(&mut self, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("rm fail"))
    }

    fn warn(&mut self, path: &Path, error: std::io::Error) {
        self.warnings.push((path.to_owned(), error.to_string()));
    }
}

// npm/cli workspaces/arborist/test/arborist/reify.js:794
#[test]
fn fail_retiring_shallow_nodes() {
    for fail_on in 1..=4 {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let stage = root.join("stage");
        let members = BTreeSet::from(["a".to_owned()]);
        for name in ["", "a"] {
            populate(&root.join(name), "old");
            populate(&stage.join(name), "new");
        }
        let mut ops = Failure {
            fail_on,
            calls: 0,
            warnings: Vec::new(),
        };
        let err = super::publish_with(root, &stage, &members, || panic!("build"), &mut ops)
            .unwrap_err();
        assert_eq!(err.message, "rename fail");
        assert!(ops.warnings.is_empty());
        for name in ["", "a"] {
            let dir = root.join(name);
            assert!(dir.join("node_modules/old").is_file());
            assert!(!dir.join("node_modules/new").exists());
            assert!(stage.join(name).join("node_modules/new").is_file());
            assert!(!backup(&dir).exists());
        }
    }
}

// npm/cli workspaces/arborist/test/arborist/reify.js:1125
#[test]
fn failed_cleanup_preserves_successful_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let stage = root.join("stage");
    populate(&root, "old");
    populate(&stage, "new");
    let mut ops = Failure {
        fail_on: 0,
        calls: 0,
        warnings: Vec::new(),
    };
    super::publish_with(&root, &stage, &BTreeSet::new(), || Ok(()), &mut ops).unwrap();
    assert_eq!(ops.warnings, [(backup(&root), "rm fail".to_owned())]);
    assert!(root.join("node_modules/new").is_file());
    assert!(backup(&root).join("old").is_file());
}
