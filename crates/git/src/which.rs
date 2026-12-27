//! Resolve the Git binary independently of the repository being fetched.
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default)]
pub enum GitBinary<'a> {
    #[default]
    Auto,
    Disabled,
    Explicit(&'a Path),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoGit;

impl NoGit {
    pub const CODE: &'static str = "ENOGIT";
}

impl std::fmt::Display for NoGit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("No git binary found in $PATH")
    }
}

impl std::error::Error for NoGit {}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub fn which_in(binary: GitBinary<'_>, path: &OsStr) -> Result<PathBuf, NoGit> {
    match binary {
        GitBinary::Explicit(p) if !p.as_os_str().is_empty() => return Ok(p.to_owned()),
        GitBinary::Disabled => return Err(NoGit),
        _ => {}
    }
    // Relative entries would resolve inside the checkout when changing cwd.
    env::split_paths(path)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(if cfg!(windows) { "git.exe" } else { "git" }))
        .find(|p| executable(p))
        .ok_or(NoGit)
}

pub fn which(binary: GitBinary<'_>) -> Result<PathBuf, NoGit> {
    which_in(binary, &env::var_os("PATH").unwrap_or_default())
}
