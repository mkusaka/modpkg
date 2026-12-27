//! Deterministic sibling names from Arborist lib/retire-path.js.
use base64::{engine::general_purpose::STANDARD, Engine};
use std::io;
use std::path::{Path, PathBuf};

pub fn retire_path(from: &Path) -> io::Result<PathBuf> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid package path");
    let raw = from.to_str().ok_or_else(invalid)?;
    let name = from
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)?;
    let digest = modpkg_ssri::from_data(raw.as_bytes(), "sha1")?;
    let suffix: String = STANDARD
        .encode(digest.digest)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    std::path::absolute(from.with_file_name(format!(".{name}-{suffix}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_sibling() {
        let from = Path::new("/path/to/some/thing");
        let expected = std::path::absolute("/path/to/some/.thing-4GeEMv8c").unwrap();
        assert_eq!(retire_path(from).unwrap(), expected);
    }
}
