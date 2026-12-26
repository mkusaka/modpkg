//! Registry and file policy matching from lib/script-allowed.js.
//! Never infer registry identity from a dependency's package.json.
use modpkg_node_semver::SemVer;
use modpkg_npm_package_arg::{npa, Kind};
use serde_json::Value;
use std::path::Path;

pub(crate) fn version_from_tgz(resolved: &str) -> Option<(String, &str)> {
    let path = resolved
        .strip_prefix("https://")
        .or_else(|| resolved.strip_prefix("http://"))?;
    if path.contains(['?', '#', '\\']) {
        return None;
    }
    let (authority, path) = path.split_once('/')?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (prefix, base) = path.rsplit_once("/-/")?;
    let prefix = prefix.replace("%2F", "/").replace("%2f", "/");
    let mut parts = prefix.rsplit('/');
    let name = parts.next()?;
    let version = base
        .strip_suffix(".tgz")?
        .strip_prefix(name)?
        .strip_prefix('-')?;
    SemVer::parse(version).ok()?;
    let full = match parts.next() {
        Some(scope) if scope.starts_with('@') => format!("{scope}/{name}"),
        _ => name.to_owned(),
    };
    Some((full, version))
}

/// Some(false) is an explicit denial. None indicates no reviewed entry.
pub fn is_script_allowed(policy: &Value, resolved: &str, registry: bool) -> Option<bool> {
    let identity = registry.then(|| version_from_tgz(resolved)).flatten();
    let mut result = None;
    for (key, value) in policy.as_object()? {
        let Some(allow) = value.as_bool() else {
            continue;
        };
        let Ok(spec) = npa(key, Path::new(".")) else {
            continue;
        };
        let matched = match spec.kind {
            Kind::File | Kind::Directory => spec.save_spec.as_deref() == Some(resolved),
            Kind::Remote => key == resolved,
            Kind::Range | Kind::Version => {
                let Some((name, version)) = &identity else {
                    continue;
                };
                if spec.name.as_deref() != Some(name.as_str()) {
                    continue;
                }
                let range = spec.fetch_spec.as_deref().unwrap_or("");
                let mut versions = range.split("||").map(str::trim);
                matches!(range, "*" | "")
                    || (versions.clone().all(|v| SemVer::parse(v).is_ok())
                        && versions.any(|v| v == *version))
            }
            _ => false,
        };
        if matched {
            if !allow {
                return Some(false);
            }
            result = Some(true);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn identity_and_deny_precedence() {
        let url = "https://registry.example/sub/@scope%2fpkg/-/pkg-1.2.3.tgz";
        for (key, expected) in [
            ("@scope/pkg", Some(true)),
            ("@scope/pkg@*", Some(true)),
            ("@scope/pkg@1.2.3", Some(true)),
            ("@scope/pkg@1.2.3 || 2.3.4", Some(true)),
            ("@scope/pkg@latest", None),
            ("@scope/pkg@^1", None),
            ("pkg", None),
        ] {
            assert_eq!(
                is_script_allowed(&json!({key:true}), url, true),
                expected,
                "{key}"
            );
        }
        assert_eq!(
            is_script_allowed(
                &json!({"@scope/pkg":true,"@scope/pkg@1.2.3":false}),
                url,
                true
            ),
            Some(false)
        );
        assert_eq!(
            is_script_allowed(&json!({"@scope/pkg":true}), url, false),
            None
        );
        assert_eq!(
            is_script_allowed(&json!({url:true}), url, false),
            Some(true)
        );
        assert_eq!(
            is_script_allowed(&json!({"file:dep.tgz":true}), "file:dep.tgz", false),
            Some(true)
        );
    }
}
