//! Arborist lib/relpath.js, using resolved filesystem paths.
use modpkg_npm_package_arg::relative;
use std::path::Path;

pub fn relpath(from: &Path, to: &Path) -> String {
    let path = if from.components().next() == to.components().next() {
        relative(from, to)
    } else {
        to.to_owned()
    };
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_path() {
        assert_eq!(relpath(Path::new("/a/b/c"), Path::new("/a/b/c/d/e")), "d/e");
    }

    #[cfg(windows)]
    #[test]
    fn native_windows_separators() {
        let base = Path::new(r"\a\b\c");
        let file = Path::new(r"\a\b\c\d\e");
        assert_eq!(relpath(base, file), "d/e");
    }
}
