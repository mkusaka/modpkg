//! Resolve the local prefix for the prefix and root commands.
use std::path::PathBuf;
pub fn local_prefix() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    Ok(cwd
        .ancestors()
        .find(|dir| dir.join("package.json").is_file() || dir.join("node_modules").is_dir())
        .unwrap_or(&cwd)
        .to_owned())
}
