//! npm/git lib/is.js, find.js and is-clean.js.
use std::{
    io,
    path::{Path, PathBuf},
};

/// A .git file may identify a linked worktree, just as a directory can.
pub fn is_git(cwd: Option<&Path>) -> bool {
    cwd.unwrap_or_else(|| Path::new(".")).join(".git").exists()
}

/// Search upwards, including the boundary itself.
pub fn find(cwd: Option<&Path>, root: Option<&Path>) -> io::Result<Option<PathBuf>> {
    let mut path = match cwd {
        Some(path) => path.to_owned(),
        None => std::env::current_dir()?,
    };
    loop {
        if is_git(Some(&path)) {
            return Ok(Some(path));
        }
        if Some(path.as_path()) == root || !path.pop() {
            return Ok(None);
        }
    }
}

/// Check a trusted local checkout, ignoring untracked files as npm does.
/// Remote packages never run status inside their own checkout.
pub fn is_clean(cwd: Option<&Path>) -> io::Result<bool> {
    let path = match cwd {
        Some(path) => std::path::absolute(path)?,
        None => std::env::current_dir()?,
    };
    let home = tempfile::tempdir()?;
    let url =
        url::Url::from_directory_path(&path).map_err(|_| io::Error::other("EGIT: invalid path"))?;
    let output = crate::revs::git(home.path(), &url)?
        .current_dir(&path)
        .env_remove("GIT_CEILING_DIRECTORIES")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v1",
            "-uno",
        ])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other("EGIT: unable to read working tree status"));
    }
    Ok(output.stdout.trim_ascii().is_empty())
}
