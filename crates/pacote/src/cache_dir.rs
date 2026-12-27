//! Platform defaults from npm/pacote lib/util/cache-dir.js.
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub struct CacheDirs {
    pub cacache: PathBuf,
    pub tufcache: PathBuf,
}

pub fn resolve(
    windows: bool,
    home: Option<&Path>,
    local_app_data: Option<&Path>,
    temp: &Path,
    uid: Option<u32>,
    pid: u32,
) -> CacheDirs {
    let base = local_app_data
        .filter(|p| windows && !p.as_os_str().is_empty())
        .or_else(|| home.filter(|p| !p.as_os_str().is_empty()))
        .map(Path::to_owned)
        .unwrap_or_else(|| temp.join(format!("npm-{}", uid.unwrap_or(pid))));
    let root = base.join(if windows { "npm-cache" } else { ".npm" });
    CacheDirs {
        cacache: root.join("_cacache"),
        tufcache: root.join("_tuf"),
    }
}

pub fn cache_dir() -> CacheDirs {
    #[cfg(unix)]
    let uid = Some(rustix::process::getuid().as_raw());
    #[cfg(not(unix))]
    let uid = None;
    let app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    resolve(
        cfg!(windows),
        std::env::home_dir().as_deref(),
        app.as_deref(),
        &std::env::temp_dir(),
        uid,
        std::process::id(),
    )
}
