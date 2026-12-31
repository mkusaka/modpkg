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
    find_with(cwd, root, |path| is_git(Some(path)))
}

fn find_with(
    cwd: Option<&Path>,
    root: Option<&Path>,
    mut check: impl FnMut(&Path) -> bool,
) -> io::Result<Option<PathBuf>> {
    let mut path = match cwd {
        Some(path) => path.to_owned(),
        None => std::env::current_dir()?,
    };
    loop {
        if check(&path) {
            return Ok(Some(path));
        }
        if Some(path.as_path()) == root || path == Path::new(".") || !path.pop() {
            return Ok(None);
        }
        // path.dirname("sub") is ".". PathBuf::pop instead leaves an
        // empty path, which would also miss an explicit "." boundary.
        if path.as_os_str().is_empty() {
            path.push(".");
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

#[cfg(test)]
mod tests {
    use super::*;

    // npm/git v8.0.0 test/find.js "stop at root dir" and
    // "find the git dir many folders up" with a relative cwd.
    #[test]
    fn relative_search_ends_at_the_current_directory() {
        let dot = Path::new(".");
        let sub = Path::new("sub");
        let cwd = sub.join("child");
        for boundary in [None, Some(dot)] {
            let found = find_with(Some(&cwd), boundary, |path| path == dot).unwrap();
            assert_eq!(found.as_deref(), Some(dot));
            let mut seen = Vec::new();
            let missing = find_with(Some(&cwd), boundary, |path| {
                seen.push(path.to_owned());
                false
            })
            .unwrap();
            assert!(missing.is_none());
            assert_eq!(seen, [cwd.clone(), sub.to_owned(), dot.to_owned()]);
        }
        let stopped = find_with(Some(&cwd), Some(sub), |path| path == dot).unwrap();
        assert!(stopped.is_none());
    }

    #[test]
    fn each_directory_is_checked_once() {
        let cwd = std::path::absolute(std::env::temp_dir()).unwrap();
        let root = cwd.ancestors().last().unwrap();
        // A non-path JS value like 1 can never equal any absolute ancestor.
        // Represent the same nonmatching boundary with a relative path.
        for boundary in [None, Some(root), Some(Path::new("1"))] {
            let mut seen = Vec::new();
            let found = find_with(Some(&cwd), boundary, |path| {
                seen.push(path.to_owned());
                false
            })
            .unwrap();
            assert!(found.is_none());
            assert_eq!(seen.last().unwrap(), root);
            assert!(seen.iter().map(PathBuf::as_path).eq(cwd.ancestors()));
        }
    }
}
