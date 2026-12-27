//! npm/git v8.0.0 test/{is,find,is-clean,make-error}.js.
use modpkg_git::{GitError, find, is_clean, is_git};
use std::{fs, path::Path, process::Command};

#[test]
fn recognize_git_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let marker = dir.join(".git");
    assert!(!is_git(Some(dir)));
    fs::write(&marker, "i am a git i swear").unwrap();
    assert!(is_git(Some(dir)));
    fs::remove_file(&marker).unwrap();
    fs::create_dir(&marker).unwrap();
    assert!(is_git(Some(dir)));
    fs::write(marker.join("index"), "a file").unwrap();
    assert!(is_git(Some(dir)));
}
#[test]
fn find_ancestors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("a/b/c/d/e");
    fs::create_dir_all(&dir).unwrap();
    assert_eq!(find(Some(&dir), Some(root)).unwrap(), None);
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join(".git/index"), "hello").unwrap();
    assert_eq!(find(Some(&dir), None).unwrap().as_deref(), Some(root));
    assert_eq!(find(Some(&dir), Some(&root.join("a"))).unwrap(), None);
    assert_eq!(find(Some(&dir), Some(root)).unwrap().as_deref(), Some(root));
    assert_eq!(find(Some(root), None).unwrap().as_deref(), Some(root));
}
// Use a child test process so other tests keep their own current directory.
fn check_default(dir: &Path, mode: &str) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "default_cwd"])
        .current_dir(dir)
        .env("MODPKG_GIT_FIXTURE_MODE", mode)
        .status()
        .unwrap();
    assert!(status.success());
}
#[test]
fn default_cwd() {
    match std::env::var("MODPKG_GIT_FIXTURE_MODE").as_deref() {
        Ok("empty") => {
            assert!(!is_git(None));
            assert!(
                find(None, Some(&std::env::current_dir().unwrap()))
                    .unwrap()
                    .is_none()
            );
        }
        Ok("dirty") => {
            assert!(!is_clean(None).unwrap());
        }
        _ => {
            let tmp = tempfile::tempdir().unwrap();
            check_default(tmp.path(), "empty");
        }
    }
}
fn git(root: &Path, args: &[&str]) {
    let result = Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("no-config"))
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?} {result:?}");
}
#[test]
fn tracked_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "--template=", "-b", "main"]);
    git(root, &["config", "user.name", "Fixture"]);
    git(root, &["config", "user.email", "fixture@example.invalid"]);
    fs::write(root.join("hello"), "world").unwrap();
    assert!(is_clean(Some(root)).unwrap());
    git(root, &["add", "hello"]);
    assert!(!is_clean(Some(root)).unwrap());
    git(root, &["commit", "-m", "x"]);
    assert!(is_clean(Some(root)).unwrap());
    fs::write(root.join("hello"), "goodbye").unwrap();
    assert!(!is_clean(Some(root)).unwrap());
    check_default(root, "dirty");
}

#[test]
fn classify_failures() {
    let missing =
        GitError::classify("error: pathspec 'foo' did not match any file(s) known to git");
    assert_eq!(missing, GitError::Pathspec);
    assert!(!missing.should_retry(1));
    assert_eq!(missing.to_string(), "The git reference could not be found");
    let unknown = GitError::classify("asdf");
    assert_eq!(unknown, GitError::Unknown);
    assert!(!unknown.should_retry(1));
    for message in [
        "SSL_ERROR_SYSCALL",
        "Failed to connect to fooblz Timed out",
        "Connection timed out",
        "The requested URL returned error: 503",
        "Operation timed out",
        "Connection reset by peer",
        "The remote end hung up unexpectedly",
        "remote error: Internal Server Error",
    ] {
        let error = GitError::classify(message);
        assert_eq!(error, GitError::Connection);
        assert!(error.should_retry(1));
        assert!(error.should_retry(2));
        assert!(!error.should_retry(3));
        assert!(!error.should_retry(69));
    }
}

#[test]
fn checkout_pinned_local_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("source repo");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "--template=", "-b", "main"]);
    git(&root, &["config", "user.name", "Fixture"]);
    git(&root, &["config", "user.email", "fixture@example.invalid"]);
    fs::write(root.join("foo"), "bar").unwrap();
    git(&root, &["add", "foo"]);
    git(&root, &["commit", "-m", "foobar"]);
    let repo = url::Url::from_directory_path(root.join(".git")).unwrap();
    let refs = modpkg_git::revs(repo.as_str(), true).unwrap();
    let sha = &refs.refs["HEAD"].sha;
    for name in ["regular", "folder with spaces"] {
        let parent = tmp.path().join(name);
        fs::create_dir(&parent).unwrap();
        let dest = modpkg_git::checkout(repo.as_str(), sha, &parent, true).unwrap();
        let cloned = url::Url::from_directory_path(dest.path()).unwrap();
        let result = modpkg_git::revs(cloned.as_str(), true).unwrap();
        assert!(result.shas.keys().eq(refs.shas.keys()));
        assert_eq!(fs::read(dest.path().join("foo")).unwrap(), b"bar");
    }
    fs::write(root.join("replacement-file"), "replacement contents").unwrap();
    git(&root, &["add", "replacement-file"]);
    git(&root, &["commit", "-m", "replacement commit"]);
    git(&root, &["replace", sha, "HEAD"]);
    let dest = modpkg_git::checkout(repo.as_str(), sha, tmp.path(), true).unwrap();
    assert_eq!(fs::read(dest.path().join("foo")).unwrap(), b"bar");
    assert!(!dest.path().join("replacement-file").exists());
}
