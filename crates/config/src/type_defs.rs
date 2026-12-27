//! Native validators corresponding to npm's config/lib/type-defs.js.
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn validate_semver(field: &mut Value) -> bool {
    let Some(version) = field.as_str().and_then(modpkg_node_semver::valid) else {
        return false;
    };
    *field = Value::String(version);
    true
}

pub fn validate_path(field: &mut Value, home: &Path, cwd: &Path) -> bool {
    let Some(value) = field.as_str() else {
        return false;
    };
    *field = Value::String(
        resolve_path(value, home, cwd)
            .to_string_lossy()
            .into_owned(),
    );
    true
}

pub(crate) fn resolve_path(value: &str, home: &Path, cwd: &Path) -> PathBuf {
    platform_path(value, home, cwd, cfg!(windows))
}

pub(crate) fn platform_path(value: &str, home: &Path, cwd: &Path, windows: bool) -> PathBuf {
    if let Some(v) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\").filter(|_| windows))
    {
        home.join(v)
    } else {
        cwd.join(value)
    }
}
