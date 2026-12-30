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
        let path = if self.is_windows() && path.contains('\\') {
            normalized = path.replace('\\', "/");
            normalized.as_str()
        } else {
            path
        };
        self.get_paths(Path::new(path), pkg, top, global)?
            .into_iter()
            .map(|p| {
                let path = p
                    .into_os_string()
                    .into_string()
                    .map_err(|_| io::Error::other("invalid link path"))?;
                Ok(if self.is_windows() {
                    path.replace('/', "\\")
                } else if cfg!(windows) {
                    path.replace('\\', "/")
                } else {
                    path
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
            let bins = result.len();
            result.reserve(man.len());
            for value in man {
                let Some(page) = value.as_str().and_then(|s| legacy_man_path(&root, s)) else {
                    result.truncate(bins);
                    break;
                };
                result.push(page);
            }
        }
        Ok(result)
    }
}

// npm/cli 7acc3775 bin-links/lib/get-paths.js groups the plain,
// cmd and PowerShell paths for every Windows command.
#[test]
fn windows_paths_accept_both_separator_styles_for_scoped_packages() {
    let pkg = serde_json::json!({"bin":{"one":"a.js","two":"b.js"}});
    let slash = "C:/pkg/node_modules/@scope/demo";
    let backslash = r"C:\pkg\node_modules\@scope\demo";
    for root in [slash, backslash] {
        let paths = Platform::Windows
            .rendered_paths(root, &pkg, false, false)
            .unwrap();
        assert_eq!(
            paths,
            [
                r"C:\pkg\node_modules\.bin\one",
                r"C:\pkg\node_modules\.bin\one.cmd",
                r"C:\pkg\node_modules\.bin\one.ps1",
                r"C:\pkg\node_modules\.bin\two",
                r"C:\pkg\node_modules\.bin\two.cmd",
                r"C:\pkg\node_modules\.bin\two.ps1",
            ]
        );
    }
}

fn legacy_man_path(root: &Path, page: &str) -> Option<PathBuf> {
    // npm validates the complete path before extracting the basename.
    let name = page.strip_suffix(".gz").unwrap_or(page);
    let (stem, section) = name.rsplit_once('.')?;
    if stem.is_empty()
        || stem.ends_with(['\n', '\r', '\u{2028}', '\u{2029}'])
        || section.is_empty()
        || !section.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    // extname(".3") is empty even though "docs/.3" passed the regexp.
    let section = if stem.ends_with('/') { "" } else { section };
    let base = page.rsplit('/').next().unwrap_or(page);
    Some(root.join(format!("man{section}")).join(base))
}

// npm/cli 7acc3775 bin-links/lib/get-paths.js returns only the
// original binSet when even the last manual page is invalid.
#[test]
fn one_invalid_manual_page_removes_all_pages_but_keeps_command_paths() {
    let pkg_path = "/prefix/lib/node_modules/@org/pkg";
    let mut pkg = serde_json::json!({
        "bin":{"tool":"cli.js"},
        "man":["docs/tool.1","docs/tool.12.gz","docs/.3.gz"]
    });
    let paths = |pkg: &Value| {
        Platform::Posix
            .rendered_paths(pkg_path, pkg, true, true)
            .unwrap()
    };
    assert_eq!(
        paths(&pkg),
        [
            "/prefix/bin/tool",
            "/prefix/share/man/man1/tool.1",
            "/prefix/share/man/man12/tool.12.gz",
            "/prefix/share/man/man/.3.gz",
        ]
    );
    for bad in ["tool.x", "tool.1.GZ", ".3", "tool.1\n"] {
        pkg["man"][2] = bad.into();
        assert_eq!(paths(&pkg), ["/prefix/bin/tool"]);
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
