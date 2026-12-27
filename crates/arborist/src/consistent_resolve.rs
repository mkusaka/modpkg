//! Lockfile resolution formatting from @npmcli/arborist/lib/consistent-resolve.js.
//! The result can contain URL userinfo and is not suitable for logging.
use modpkg_npm_package_arg::{npa, relative, Kind};
use serde_json::Value;
use std::path::Path;

pub fn consistent_resolve(
    resolved: Option<&Value>,
    from: &Path,
    to: Option<&Path>,
    rel_paths: bool,
) -> Option<String> {
    let raw = resolved?.as_str().filter(|s| !s.is_empty())?;
    let Ok(spec) = npa(raw, from) else {
        return Some(raw.into());
    };
    if matches!(spec.kind, Kind::File | Kind::Directory) {
        let path = spec.fetch_spec?;
        if let Some(base) = to.filter(|_| rel_paths) {
            let base = std::path::absolute(base).ok()?;
            let file = Path::new(&path);
            let rel = if base.components().next() == file.components().next() {
                relative(&base, file)
            } else {
                file.to_owned()
            };
            let text = rel.to_string_lossy().replace('\\', "/");
            return Some(format!("file:{text}"));
        }
        return Some(format!("file:{path}"));
    }
    if spec.hosted.is_some() {
        if let Some(host) = modpkg_hosted_git_info::from_url(&spec.raw_spec) {
            let https = host.auth.is_some() || host.representation == "https";
            let scheme = if https { "https" } else { "sshurl" };
            return Some(host.render(scheme, false, false));
        }
    }
    if spec.kind == Kind::Git {
        return spec.save_spec;
    }
    if spec.raw_spec == "*" {
        Some(spec.raw)
    } else {
        Some(spec.raw_spec)
    }
}
