//! npm/git test/index.js and test/which.js.
use modpkg_git::{GitBinary, GitError, NoGit, which, which_in};
use std::{env, path::Path};

#[test]
fn which_git() {
    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().as_os_str();
    let foo = Path::new("foo");
    assert_eq!(which(GitBinary::Explicit(foo)).unwrap(), foo);
    assert_eq!(which_in(GitBinary::Explicit(foo), path).unwrap(), foo);
    for err in [which(GitBinary::Disabled), which_in(GitBinary::Auto, path)] {
        let err = err.unwrap_err();
        assert_eq!(err, NoGit);
        assert_eq!(NoGit::CODE, "ENOGIT");
        assert_eq!(err.to_string(), "No git binary found in $PATH");
    }
    let git = which(GitBinary::Auto).unwrap();
    assert!(git.is_absolute() && git.is_file());
    let search = env::join_paths([empty.path(), git.parent().unwrap()]).unwrap();
    assert_eq!(which_in(GitBinary::Auto, &search).unwrap(), git);
}

#[test]
fn public_api() {
    assert!(modpkg_git::clone("invalid", "invalid", Path::new("."), true).is_err());
    assert!(modpkg_git::revs("invalid", true).is_err());
    let version = modpkg_git::spawn(&["--version"]).unwrap();
    assert!(version.starts_with(b"git version "));
    let explicit = modpkg_git::spawn(&["--no-replace-objects", "--version"]).unwrap();
    assert_eq!(explicit, version);
    assert_eq!(GitError::Connection.class_name(), "GitConnectionError");
    assert_eq!(GitError::Pathspec.class_name(), "GitPathspecError");
    assert_eq!(GitError::Unknown.class_name(), "GitUnknownError");
}

#[test]
fn disabled_git_fails_before_spawning_status() {
    let error = modpkg_git::spawn_configured(
        &["status"],
        Default::default(),
        GitBinary::Disabled,
        &Default::default(),
        |_| panic!("disabled Git must never retry"),
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(error.to_string(), "ENOGIT: No git binary found in $PATH");
}
