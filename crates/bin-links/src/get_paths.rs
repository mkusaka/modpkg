use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid package location"))
}

pub fn get_node_modules(path: &Path) -> io::Result<&Path> {
    let parent_dir = parent(path)?;
    let nm = if parent_dir.ends_with("node_modules") {
        parent_dir
    } else {
        parent(parent_dir)?
    };
    if !nm.ends_with("node_modules") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected node_modules package",
        ));
    }
    Ok(nm)
}

pub fn get_prefix(path: &Path) -> io::Result<&Path> {
    parent(get_node_modules(path)?)
}

/// Target convention for link planning. Filesystem writes always use the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    Posix,
    Windows,
}

impl Platform {
    pub const fn native() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Posix
        }
    }

    pub fn from_node(platform: &str) -> Self {
        if platform == "win32" {
            Self::Windows
        } else {
            Self::Posix
        }
    }

    pub fn is_windows(self) -> bool {
        self == Self::Windows
    }

    pub fn bin_target(self, path: &Path, top: bool) -> io::Result<PathBuf> {
        if !top {
            return Ok(get_node_modules(path)?.join(".bin"));
        }
        let prefix = get_prefix(path)?;
        if self.is_windows() {
            Ok(prefix.into())
        } else {
            Ok(parent(prefix)?.join("bin"))
        }
    }

    pub fn man_target(self, path: &Path, top: bool) -> io::Result<Option<PathBuf>> {
        if !top || self.is_windows() {
            return Ok(None);
        }
        Ok(Some(parent(get_prefix(path)?)?.join("share/man")))
    }

    fn append_shims(self, result: &mut Vec<PathBuf>, dest: PathBuf) {
        let first = result.len();
        result.push(dest);
        if self.is_windows() {
            for ext in [".cmd", ".ps1"] {
                let mut name = result[first].as_os_str().to_owned();
                name.push(ext);
                result.push(name.into());
            }
        }
    }

    pub(crate) fn shims(self, dest: &Path) -> Vec<PathBuf> {
        let mut result = Vec::with_capacity(if self.is_windows() { 3 } else { 1 });
        self.append_shims(&mut result, dest.to_owned());
        result
    }

    /// Plan links for another platform using its path separators.
    /// Accept both slash styles for Windows paths, including scoped packages.
    pub fn rendered_paths(
        self,
        path: &str,
        pkg: &Value,
        top: bool,
        global: bool,
    ) -> io::Result<Vec<String>> {
        let normalized;
        let path = if self.is_windows() {
            normalized = path.replace('\\', "/");
            normalized.as_str()
        } else {
            path
        };
        self.get_paths(Path::new(path), pkg, top, global)?
            .into_iter()
            .map(|p| {
                let Some(path) = p.to_str() else {
                    return Err(io::Error::other("invalid link path"));
                };
                Ok(if self.is_windows() {
                    path.replace('/', "\\")
                } else if cfg!(windows) {
                    path.replace('\\', "/")
                } else {
                    path.to_owned()
                })
            })
            .collect()
    }

    fn get_paths(
        self,
        path: &Path,
        pkg: &Value,
        top: bool,
        global: bool,
    ) -> io::Result<Vec<PathBuf>> {
        if top && !global {
            return Ok(vec![]);
        }
        let target = self.bin_target(path, top)?;
        let bins = crate::normalize::bins_for(pkg, self);
        let per_bin = if self.is_windows() { 3 } else { 1 };
        let mut result = Vec::with_capacity(bins.len() * per_bin);
        for (key, _) in bins {
            self.append_shims(&mut result, target.join(key));
        }
        // Legacy man paths are returned for uninstall only.
        if let Some(root) = self.man_target(path, top)?
            && let Some(man) = pkg["man"].as_array()
        {
            let mut pages = Vec::new();
            for value in man {
                let Some(page) = value.as_str() else {
                    return Ok(result);
                };
                // npm validates the complete path before extracting the basename.
                let name = page.strip_suffix(".gz").unwrap_or(page);
                let Some((stem, section)) = name.rsplit_once('.') else {
                    return Ok(result);
                };
                if stem.is_empty()
                    || stem.ends_with(['\n', '\r', '\u{2028}', '\u{2029}'])
                    || section.is_empty()
                    || !section.bytes().all(|c| c.is_ascii_digit())
                {
                    return Ok(result);
                }
                // extname(".3") is empty even though "docs/.3" passed the regexp.
                let section = if stem.ends_with('/') { "" } else { section };
                let base = page.rsplit('/').next().unwrap_or(page);
                pages.push(root.join(format!("man{section}")).join(base));
            }
            result.extend(pages);
        }
        Ok(result)
    }
}

pub fn bin_target(path: &Path, top: bool) -> io::Result<PathBuf> {
    Platform::native().bin_target(path, top)
}

pub fn man_target(path: &Path, top: bool) -> io::Result<Option<PathBuf>> {
    Platform::native().man_target(path, top)
}

#[cfg(windows)]
pub(crate) fn shims(dest: &Path) -> Vec<PathBuf> {
    Platform::native().shims(dest)
}

pub fn get_paths(path: &Path, pkg: &Value, top: bool, global: bool) -> io::Result<Vec<PathBuf>> {
    Platform::native().get_paths(path, pkg, top, global)
}
