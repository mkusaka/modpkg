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
        super::rename_directory(source, target)
    }

    fn remove(&mut self, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("rm fail"))
    }

    fn warn(&mut self, path: &Path, error: std::io::Error) {
        self.warnings.push((path.to_owned(), error.to_string()));
    }
}

fn publication_timers() -> (crate::timing::Guard, std::sync::mpsc::Receiver<String>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = crate::timing::listen(move |name, _| tx.send(name.to_owned()).unwrap());
    (guard, rx)
}

#[test]
fn workspace_retirement_is_one_phase_and_trash_requires_commit() {
    for commit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let stage = root.join("stage");
        let members = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
        for name in ["", "a", "b"] {
            populate(&root.join(name), "old");
            populate(&stage.join(name), "new");
        }
        let (_guard, events) = publication_timers();
        let result = publish(&root, &stage, &members, || {
            if commit {
                Ok(())
            } else {
                rejected()
            }
        });
        let phases = events.try_iter().collect::<Vec<_>>();
        if commit {
            result.unwrap();
            assert_eq!(phases, ["reify:retireShallow", "reify:trash"]);
        } else {
            assert_eq!(result.unwrap_err().code, "ESTRICTALLOWSCRIPTS");
            assert_eq!(phases, ["reify:retireShallow"]);
        }
        for name in ["", "a", "b"] {
            let dir = root.join(name);
            assert_eq!(dir.join("node_modules/new").is_file(), commit);
            assert_eq!(dir.join("node_modules/old").is_file(), !commit);
            assert!(!backup(&dir).exists());
        }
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
        let (_guard, events) = publication_timers();
        let err =
            super::publish_with(root, &stage, &members, || panic!("build"), &mut ops).unwrap_err();
        let phases = events.try_iter().collect::<Vec<_>>();
        assert_eq!(phases, ["reify:retireShallow"]);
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
    let (_guard, events) = publication_timers();
    super::publish_with(&root, &stage, &BTreeSet::new(), || Ok(()), &mut ops).unwrap();
    assert_eq!(
        events.try_iter().collect::<Vec<_>>(),
        ["reify:retireShallow", "reify:trash"]
    );
    assert_eq!(ops.warnings, [(backup(&root), "rm fail".to_owned())]);
    assert!(root.join("node_modules/new").is_file());
    assert!(backup(&root).join("old").is_file());
}

// npm/cli reify.js:1099. Each workspace transaction covers a complete
// directory, so fail the two member restores while allowing root recovery.
#[derive(Default)]
struct FailMemberRestores(usize);

impl super::Publication for FailMemberRestores {
    fn rename(&mut self, source: &Path, target: &Path) -> std::io::Result<()> {
        let owner = target.parent().unwrap();
        if source == backup(owner) && (owner.ends_with("a") || owner.ends_with("b")) {
            self.0 += 1;
            return Err(std::io::Error::other("cannot restore child"));
        }
        super::rename_directory(source, target)
    }
}

fn fail_restoring_children(strict: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let stage = root.join("stage");
    let members = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
    for name in ["", "a", "b"] {
        populate(&root.join(name), "old");
        populate(&stage.join(name), "new");
    }
    let code = if strict {
        "ESTRICTALLOWSCRIPTS"
    } else {
        "EBUILD"
    };
    let fail = || Err(Error::new(code, "build failed"));
    let mut ops = FailMemberRestores::default();
    let err = super::publish_with(&root, &stage, &members, fail, &mut ops).unwrap_err();
    assert_eq!(ops.0, 2);
    assert!(root.join("node_modules/old").is_file());
    for name in ["a", "b"] {
        let member = root.join(name);
        assert!(backup(&member).join("old").is_file());
        if strict {
            let modules = member.join("node_modules");
            let prefix = format!("Failed to restore {} from ", modules.display());
            assert!(err.message.contains(&prefix), "{err}");
        }
    }
    if strict {
        assert_eq!(err.code, "EREIFYROLLBACK");
        assert_eq!(err.message.matches("cannot restore child").count(), 2);
        let cause = "Cause (ESTRICTALLOWSCRIPTS): build failed";
        assert!(err.message.contains(cause), "{err}");
    } else {
        assert_eq!(err.code, "EIO");
        assert_eq!(err.message, "cannot restore child");
    }
}

#[test]
fn strict_rejection() {
    fail_restoring_children(true);
}

#[test]
fn other_build_failure() {
    fail_restoring_children(false);
}

// npm/cli reify.js:954,979. The Rust sparse tree is created beside the
// installed tree before publication. No old lockfile inflation is needed.
struct SparseFailure<'a> {
    fail_remove: bool,
    warnings: &'a mut Vec<(std::path::PathBuf, String)>,
}

impl super::Publication for SparseFailure<'_> {
    fn mkdir(&mut self, path: &Path) -> std::io::Result<()> {
        if path.ends_with("node_modules") {
            return Err(std::io::Error::other("poop"));
        }
        fs::create_dir(path)
    }

    fn remove(&mut self, path: &Path) -> std::io::Result<()> {
        if self.fail_remove {
            return Err(std::io::Error::other("rm fail"));
        }
        fs::remove_dir_all(path)
    }

    fn warn(&mut self, path: &Path, error: std::io::Error) {
        self.warnings.push((path.to_owned(), error.to_string()));
    }
}

fn sparse_rollback(fail_remove: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    populate(root, "old");
    let stage = root.join(format!(".modpkg-stage-{}", std::process::id()));
    let mut warnings = Vec::new();
    let ops = SparseFailure {
        fail_remove,
        warnings: &mut warnings,
    };
    let err = super::sparse_tree(root, ops, || Ok(())).err().unwrap();
    assert_eq!(err.code, "EIO");
    assert_eq!(err.message, "poop");
    assert!(root.join("node_modules/old").is_file());
    assert!(!backup(root).exists());
    if fail_remove {
        assert!(stage.is_dir());
        assert_eq!(warnings, [(stage, "rm fail".to_owned())]);
    } else {
        assert!(!stage.exists());
        assert!(warnings.is_empty());
    }
}

#[test]
fn fail_creating_sparse_tree() {
    sparse_rollback(false);
}

#[test]
fn fail_rolling_back_from_creating_sparse_tree() {
    sparse_rollback(true);
}

#[test]
fn preexisting_stage_is_never_cleaned() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let stage = root.join(format!(".modpkg-stage-{}", std::process::id()));
    populate(&stage, "unrelated");
    let result = super::sparse_tree(root, super::Filesystem, || panic!("unowned stage"));
    assert!(result.is_err());
    assert!(stage.join("node_modules/unrelated").is_file());
}

// npm/cli reify.js:822,860,888,926. Inject the rename error before it
// creates the destination, as in fspMock. Fail the root after a member
// swap so a cleanup failure exercises an actual rollback.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Collision {
    Transient,
    CleanupFailed,
    Persistent,
    EmptyDirectory,
    OccupiedDirectory,
    Link,
}

struct RetireCollision {
    root: std::path::PathBuf,
    kind: std::io::ErrorKind,
    mode: Collision,
    attempts: usize,
    cleanup: usize,
}

impl super::Publication for RetireCollision {
    fn rename(&mut self, source: &Path, target: &Path) -> std::io::Result<()> {
        if target != backup(&self.root) {
            return super::rename_directory(source, target);
        }
        self.attempts += 1;
        if self.attempts == 1 {
            match self.mode {
                Collision::EmptyDirectory => fs::create_dir(target)?,
                Collision::OccupiedDirectory => {
                    fs::create_dir(target)?;
                    fs::write(target.join("keep"), "keep")?;
                }
                Collision::Link => symlink(&self.root.join("unrelated"), target),
                _ => {}
            }
        }
        if self.attempts == 1 || self.mode == Collision::Persistent {
            return Err(std::io::Error::new(self.kind, "rename fail"));
        }
        super::rename_directory(source, target)
    }

    fn clear_retired(&mut self, path: &Path) -> Result<(), Error> {
        self.cleanup += 1;
        if self.mode == Collision::CleanupFailed {
            return Err(Error::new("EIO", "rm fail"));
        }
        super::Publication::clear_retired(&mut super::Filesystem, path)
    }
}

fn retire_collision(kind: std::io::ErrorKind, mode: Collision) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let stage = root.join("stage");
    let members = BTreeSet::from(["a".to_owned()]);
    for name in ["a", ""] {
        populate(&root.join(name), "old");
        populate(&stage.join(name), "new");
    }
    let unrelated = root.join("unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::write(unrelated.join("keep"), "keep").unwrap();
    let mut ops = RetireCollision {
        root: root.clone(),
        kind,
        mode,
        attempts: 0,
        cleanup: 0,
    };
    let mut built = false;
    let build = || {
        built = true;
        Ok(())
    };
    let result = super::publish_with(&root, &stage, &members, build, &mut ops);
    let success = mode == Collision::Transient;
    assert_eq!(built, success);
    assert_eq!(ops.cleanup, 1);
    let retried = success || mode == Collision::Persistent;
    assert_eq!(ops.attempts, if retried { 2 } else { 1 });
    for name in ["a", ""] {
        let modules = root.join(name).join("node_modules");
        assert_eq!(modules.join("new").is_file(), success);
        assert_eq!(modules.join("old").is_file(), !success);
    }
    assert!(!backup(&root.join("a")).exists());
    let target = backup(&root);
    if success {
        result.unwrap();
        assert!(!target.exists());
        return;
    }
    let err = result.unwrap_err();
    match mode {
        Collision::CleanupFailed => assert_eq!(err.message, "rm fail"),
        Collision::Persistent => assert_eq!(err.message, "rename fail"),
        Collision::EmptyDirectory => {
            assert_eq!(err.code, "EEXIST");
            assert_eq!(fs::read_dir(target).unwrap().count(), 0);
        }
        Collision::OccupiedDirectory | Collision::Link => {
            assert_eq!(err.code, "EEXIST");
            assert_eq!(target.is_symlink(), mode == Collision::Link);
            assert_eq!(fs::read_to_string(target.join("keep")).unwrap(), "keep");
        }
        Collision::Transient => unreachable!(),
    }
}

#[test]
fn fail_retiring_nodes_after_eexist() {
    retire_collision(std::io::ErrorKind::AlreadyExists, Collision::CleanupFailed);
}

#[test]
fn transient_eexist_retries_retirement() {
    retire_collision(std::io::ErrorKind::AlreadyExists, Collision::Transient);
}

#[test]
fn fail_retiring_nodes_after_enotempty() {
    let kind = std::io::ErrorKind::DirectoryNotEmpty;
    retire_collision(kind, Collision::CleanupFailed);
}

#[test]
fn transient_enotempty_retries_retirement() {
    retire_collision(std::io::ErrorKind::DirectoryNotEmpty, Collision::Transient);
}

#[test]
fn never_replace_an_unowned_backup_or_retry_twice() {
    for mode in [
        Collision::Persistent,
        Collision::EmptyDirectory,
        Collision::OccupiedDirectory,
        Collision::Link,
    ] {
        retire_collision(std::io::ErrorKind::AlreadyExists, mode);
    }
}

// npm/cli reify.js:1068. The Rust transaction moves the directory
// containing the staged unchanged children in one operation.
struct FailUnchangedMove;

impl super::Publication for FailUnchangedMove {
    fn rename(&mut self, source: &Path, target: &Path) -> std::io::Result<()> {
        if source.ends_with("stage/node_modules") {
            assert!(source.join("parent/node_modules/child/index.js").is_file());
            assert!(!target.exists());
            return Err(std::io::Error::other("poop"));
        }
        super::rename_directory(source, target)
    }
}

#[test]
fn fail_moving_back_retired_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let stage = root.join("stage");
    populate(&root, "old");
    populate(&stage, "new");
    let child = "node_modules/parent/node_modules/child";
    let original = root.join(child);
    let staged = stage.join(child);
    fs::create_dir_all(&original).unwrap();
    fs::write(original.join("index.js"), "unchanged").unwrap();
    fs::create_dir_all(staged.parent().unwrap()).unwrap();
    super::copy_unselected(&original, &staged, &root).unwrap();
    let err = super::publish_with(
        &root,
        &stage,
        &BTreeSet::new(),
        || panic!("build"),
        &mut FailUnchangedMove,
    )
    .unwrap_err();
    assert_eq!(err.message, "poop");
    let contents = fs::read_to_string(original.join("index.js")).unwrap();
    assert_eq!(contents, "unchanged");
    assert!(root.join("node_modules/old").is_file());
    assert!(!root.join("node_modules/new").exists());
    assert!(!backup(&root).exists());
}

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_os = "redox",
    target_vendor = "apple"
))]
#[test]
fn late_empty_directory_cannot_be_replaced() {
    // Populate a previously vacant path *after* the application's last
    // metadata check. Plain POSIX rename would replace the empty directory.
    struct Occupy(usize);
    impl super::Publication for Occupy {
        fn rename(&mut self, source: &Path, target: &Path) -> std::io::Result<()> {
            if self.0 == 1 {
                fs::create_dir(target)?;
            }
            self.0 = self.0.saturating_sub(1);
            super::rename_directory(source, target)
        }
    }

    for step in 1..=4 {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let stage = root.join("stage");
        populate(&root, "old");
        populate(&stage, "new");
        let result =
            super::publish_with(&root, &stage, &BTreeSet::new(), rejected, &mut Occupy(step));
        let err = result.unwrap_err();
        let current = root.join("node_modules");
        let staged = stage.join("node_modules");
        let retired = backup(&root);
        let occupied = match step {
            1 => &retired,
            2 | 4 => &current,
            3 => &staged,
            _ => unreachable!(),
        };
        assert_eq!(fs::read_dir(occupied).unwrap().count(), 0, "step {step}");
        let old = if step == 1 { &current } else { &retired };
        let new = if step == 3 { &current } else { &staged };
        assert!(old.join("old").is_file(), "step {step}");
        assert!(new.join("new").is_file(), "step {step}");
        if step > 1 {
            assert_eq!(err.code, "EREIFYROLLBACK", "step {step}");
        }
    }
}

// npm/cli workspaces/arborist/test/arborist/rebuild.js:1226,1643 (ISC).
// Publication swaps each node_modules directory as a unit, so inject
// failures at precisely those rename boundaries rather than unlinking
// children of a still-usable installation.
struct DeniedRecovery {
    remove: bool,
}

impl super::Publication for DeniedRecovery {
    fn rename(&mut self, source: &Path, target: &Path) -> std::io::Result<()> {
        let owner = target.parent().unwrap();
        let denied = |message: &'static str| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, message)
        };
        if self.remove && source.join("dep").is_symlink() && owner.ends_with("stage") {
            return Err(denied("cannot remove link"));
        }
        if !self.remove && source == backup(owner) && (owner.ends_with("a") || owner.ends_with("b"))
        {
            return Err(denied("cannot restore"));
        }
        super::rename_directory(source, target)
    }
}

#[test]
fn strict_rollback_fails_to_remove_a_new_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let stage = root.join("stage");
    fs::create_dir_all(stage.join("node_modules")).unwrap();
    fs::create_dir(root.join("dep")).unwrap();
    symlink(&root.join("dep"), &stage.join("node_modules/dep"));
    let mut ops = DeniedRecovery { remove: true };
    let err = super::publish_with(&root, &stage, &BTreeSet::new(), rejected, &mut ops).unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    let detail = err.rollback.as_ref().unwrap();
    assert_eq!(detail.cause.code, "ESTRICTALLOWSCRIPTS");
    let source = std::error::Error::source(&err).unwrap();
    assert_eq!(source.to_string(), detail.cause.to_string());
    assert_eq!(detail.errors.len(), 1);
    let failed = &detail.errors[0];
    assert_eq!(failed.cause.code, "EACCES");
    assert_eq!(failed.cause.message, "cannot remove link");
    assert_eq!(failed.path, root.join("node_modules"));
    assert_eq!(failed.backup, None);
    assert!(failed.path.join("dep").is_symlink());
    assert!(err.message.starts_with(&format!(
        "Failed to restore the previous installation:\n  Failed to remove {}: cannot remove link\n",
        failed.path.display()
    )));
}

#[test]
fn strict_rollback_collects_each_denied_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let stage = root.join("stage");
    let members = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
    for name in ["", "a", "b"] {
        populate(&root.join(name), "old");
        populate(&stage.join(name), "new");
    }
    let mut ops = DeniedRecovery { remove: false };
    let err = super::publish_with(&root, &stage, &members, rejected, &mut ops).unwrap_err();
    assert_eq!(err.code, "EREIFYROLLBACK");
    let detail = err.rollback.as_ref().unwrap();
    assert_eq!(detail.cause.code, "ESTRICTALLOWSCRIPTS");
    assert_eq!(detail.errors.len(), 2);
    assert!(root.join("node_modules/old").is_file());
    for name in ["a", "b"] {
        let member = root.join(name);
        let path = member.join("node_modules");
        let failed = detail.errors.iter().find(|e| e.path == path).unwrap();
        assert_eq!(failed.cause.code, "EACCES");
        assert_eq!(failed.cause.message, "cannot restore");
        let retired = backup(&member);
        assert_eq!(failed.backup.as_ref(), Some(&retired));
        assert!(retired.join("old").is_file());
        assert!(err.message.contains(&format!(
            "Failed to restore {} from {}: cannot restore",
            path.display(),
            retired.display()
        )));
    }
}
