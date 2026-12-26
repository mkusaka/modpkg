//! Direct tarball URLs, adapted from pacote/lib/remote.js. The caller checks
//! that the request came from the root package before fetching a dependency.
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, PackageSpec};
use modpkg_npm_registry_fetch::{get_remote, validate_remote_url};
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::{
    io::{self, Error, ErrorKind},
    path::Path,
};

fn allowed(config: &Config, resolved: &str) -> io::Result<()> {
    if !matches!(config.get("allow-remote"), Some("root" | "all")) {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "EALLOWREMOTE: direct URL dependencies require --allow-remote=root",
        ));
    }
    validate_remote_url(resolved)
}
pub fn matches_origin(spec: &PackageSpec, resolved: &str) -> bool {
    spec.kind == Kind::Remote
        && spec.fetch_spec.as_deref() == Some(resolved)
        && validate_remote_url(resolved).is_ok()
}
/// Resolve the first download from an explicit root URL. Compute the lock SRI
/// from the actual archive, ignoring any integrity declared inside it.
pub fn manifest(config: &Config, spec: &PackageSpec) -> Result<Value, String> {
    let resolved = spec
        .fetch_spec
        .as_deref()
        .filter(|_| spec.kind == Kind::Remote)
        .ok_or("EINVALIDSPEC: expected a tarball URL")?;
    allowed(config, resolved).map_err(|e| e.to_string())?;
    let data = get_remote(resolved, config).map_err(|e| e.to_string())?;
    let pkg = super::file::manifest_from_bytes(Path::new("."), &data, resolved)?;
    let sri = Integrity::parse(
        pkg["integrity"]
            .as_str()
            .ok_or("EINTEGRITY: missing remote digest")?,
    )
    .map_err(|e| e.to_string())?;
    modpkg_cacache::write(&config.cache(), &sri, &data).map_err(|e| e.to_string())?;
    Ok(pkg)
}
/// Reification always requires an integrity value, even for an offline cache hit.
pub fn tarball(config: &Config, resolved: &str, sri: &str) -> io::Result<Vec<u8>> {
    allowed(config, resolved)?;
    super::cached_tarball(sri, &config.cache(), config.offline(), || {
        get_remote(resolved, config)
    })
}

/// Only attach registry credentials to tarballs within the selected registry
/// path. Other origins or paths need an explicit anonymous remote opt-in.
pub fn registry_tarball(
    config: &Config,
    registry: &str,
    resolved: &str,
    sri: &str,
) -> io::Result<Vec<u8>> {
    use modpkg_npm_registry_fetch::endpoint;
    let denied = || {
        Error::new(
            ErrorKind::PermissionDenied,
            "EALLOWREMOTE: tarball outside selected registry",
        )
    };
    let base = endpoint(registry, "").map_err(|_| denied())?;
    let candidate = endpoint(resolved, "").map_err(|_| denied())?;
    if base.origin() == candidate.origin() && candidate.path().starts_with(base.path()) {
        super::tarball_with_config(resolved, sri, config)
    } else if config.get("allow-remote") == Some("all") {
        tarball(config, resolved, sri)
    } else {
        Err(denied())
    }
}
