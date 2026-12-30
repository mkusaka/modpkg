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
    let path = if let Some(v) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\").filter(|_| windows))
        .filter(|_| !home.as_os_str().is_empty())
    {
        // parse-field uses resolve(home, suffix), so a relative home
        // still starts from cwd. Without a home the tilde stays literal.
        if home.is_absolute() {
            home.join(v)
        } else {
            cwd.join(home).join(v)
        }
    } else {
        cwd.join(value)
    };
    normalize_path(&path)
}

// Both path.resolve and path.join are lexical. Do not canonicalize
// through symlinks or require intermediate directories to exist.
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if normalized.file_name().is_some() => {
                normalized.pop();
            }
            std::path::Component::ParentDir if normalized.has_root() => {}
            other => normalized.push(other),
        }
    }
    normalized
}

/// Shared validators exposed by both the module and the Config entry point.
pub struct TypeDefinitions {
    pub semver: fn(&mut Value) -> bool,
    pub path: fn(&mut Value, &Path, &Path) -> bool,
}

pub static TYPE_DEFS: TypeDefinitions = TypeDefinitions {
    semver: validate_semver,
    path: validate_path,
};

impl crate::Config {
    pub const TYPE_DEFS: &'static TypeDefinitions = &TYPE_DEFS;
}
