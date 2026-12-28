//! npm/cli 7acc3775 workspaces/arborist/lib/relpath.js and test/relpath.js.
use modpkg_npm_package_arg::node_relative;
use std::path::Path;

pub fn relpath(from: &Path, to: &Path) -> String {
    // Resolve both paths lexically, including missing workspace targets.
    let path = node_relative(from, to).unwrap_or_else(|_| to.to_owned());
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_path() {
        assert_eq!(relpath(Path::new("/a/b/c"), Path::new("/a/b/c/d/e")), "d/e");
    }

    #[test]
    fn relative_workspace_paths() {
        let base = Path::new("packages/old/../app");
        assert_eq!(relpath(base, Path::new("tools/bin")), "../../tools/bin");
        assert_eq!(relpath(base, Path::new("packages/app")), "");
    }

    #[cfg(windows)]
    #[test]
    fn windows_case_and_drives() {
        let base = Path::new(r"C:\Repo\app");
        assert_eq!(relpath(base, Path::new(r"c:\repo\lib")), "../lib");
        assert_eq!(relpath(base, Path::new(r"D:\repo\lib")), "D:/repo/lib");
    }

    #[cfg(windows)]
    #[test]
    fn native_windows_separators() {
        let base = Path::new(r"\a\b\c");
        let file = Path::new(r"\a\b\c\d\e");
        assert_eq!(relpath(base, file), "d/e");
    }
}
